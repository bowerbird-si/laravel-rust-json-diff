// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Structural XOR hashing for JSON values, used by [`crate::JsonDiff`] array rearrangement.
//!
//! # Security notice
//!
//! [`JsonHash::xor_hash`] reproduces the non-cryptographic MD5+XOR structural hash from
//! `swaggest/json-diff` strictly for array-element matching parity. Do **not** use it for
//! security, authentication, password hashing, or tamper detection.

use crate::diff::DiffOptions;
use crate::error::{Error, LimitError};
use crate::limits::{Limits, WorkBudget};
use crate::pointer::JsonPointer;
use serde_json::Value;

/// Computes structural XOR hashes of JSON values.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonHash`.
#[derive(Debug, Clone)]
pub struct JsonHash {
    options: DiffOptions,
    limits: Limits,
}

impl Default for JsonHash {
    fn default() -> Self {
        Self::new(DiffOptions::NONE)
    }
}

impl JsonHash {
    /// Creates a new `JsonHash` with the given [`DiffOptions`] and default [`Limits`].
    ///
    /// Mirrors `JsonHash::__construct($options = 0)`.
    #[must_use]
    pub fn new(options: DiffOptions) -> Self {
        Self {
            options,
            limits: Limits::default(),
        }
    }

    /// Creates a new `JsonHash` with custom [`Limits`].
    #[must_use]
    pub fn with_limits(options: DiffOptions, limits: Limits) -> Self {
        Self { options, limits }
    }

    /// Returns the configured [`DiffOptions`].
    #[must_use]
    pub const fn options(&self) -> DiffOptions {
        self.options
    }

    /// Computes the structural XOR hash bytes of `data` at JSON Pointer prefix `path`.
    ///
    /// Mirrors `JsonHash::xorHash($data, $path = '')`.
    ///
    /// This is a non-cryptographic structural hash for diff/rearrangement parity only.
    pub fn xor_hash(&self, data: &Value, path: &str) -> Result<Vec<u8>, Error> {
        if path.len() > self.limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: path.len(),
                limit: self.limits.max_document_bytes(),
            }
            .into());
        }
        self.limits.validate_value(data)?;
        let mut budget = WorkBudget::new(&self.limits);
        let mut allocated_bytes: usize = 0;
        self.xor_hash_inner(data, path, 0, &mut budget, &mut allocated_bytes)
    }

    /// Internal recursive implementation sharing a caller's [`WorkBudget`] and byte budget.
    pub(crate) fn xor_hash_with_budget(
        &self,
        data: &Value,
        path: &str,
        budget: &mut WorkBudget,
        allocated_bytes: &mut usize,
    ) -> Result<Vec<u8>, Error> {
        if path.len() > self.limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: path.len(),
                limit: self.limits.max_document_bytes(),
            }
            .into());
        }
        self.xor_hash_inner(data, path, 0, budget, allocated_bytes)
    }

    fn charge_buf(&self, allocated_bytes: &mut usize, add: usize) -> Result<(), Error> {
        let next = allocated_bytes.saturating_add(add);
        if next > self.limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: next,
                limit: self.limits.max_document_bytes(),
            }
            .into());
        }
        *allocated_bytes = next;
        Ok(())
    }

    fn xor_hash_inner(
        &self,
        data: &Value,
        path: &str,
        depth: usize,
        budget: &mut WorkBudget,
        allocated_bytes: &mut usize,
    ) -> Result<Vec<u8>, Error> {
        let max_depth = self.limits.effective_max_depth();
        if depth > max_depth {
            return Err(LimitError::DepthExceeded { limit: max_depth }.into());
        }
        budget.charge(1)?;

        let mut acc: Vec<u8> = Vec::new();

        match data {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                let mut s = String::new();
                append_php_scalar_string(data, &mut s);
                let total_len = path.len().saturating_add(s.len());
                self.charge_buf(allocated_bytes, total_len)?;
                let mut combined = Vec::with_capacity(total_len);
                combined.extend_from_slice(path.as_bytes());
                combined.extend_from_slice(s.as_bytes());
                php_xor_assign(&mut acc, &combined);
                Ok(acc)
            }
            Value::Array(items) => {
                let rearrange = self.options.contains(DiffOptions::REARRANGE_ARRAYS);
                for (idx, item) in items.iter().enumerate() {
                    let idx_str = idx.to_string();
                    let item_path_len = path.len().saturating_add(1).saturating_add(idx_str.len());
                    self.charge_buf(allocated_bytes, item_path_len)?;
                    let mut item_path = String::with_capacity(item_path_len);
                    item_path.push_str(path);
                    item_path.push('/');
                    item_path.push_str(&idx_str);

                    let child = self.xor_hash_inner(item, &item_path, depth + 1, budget, allocated_bytes)?;
                    if rearrange {
                        let combined_len = path.len().saturating_add(child.len());
                        self.charge_buf(allocated_bytes, combined_len)?;
                        let mut item_hash = Vec::with_capacity(combined_len);
                        item_hash.extend_from_slice(path.as_bytes());
                        item_hash.extend_from_slice(&child);
                        php_xor_assign(&mut acc, &item_hash);
                    } else {
                        let buf_len = item_path.len().saturating_add(child.len());
                        self.charge_buf(allocated_bytes, buf_len)?;
                        let mut buf = Vec::with_capacity(buf_len);
                        buf.extend_from_slice(item_path.as_bytes());
                        buf.extend_from_slice(&child);
                        let digest = md5_raw(&buf);
                        php_xor_assign(&mut acc, &digest);
                    }
                }
                Ok(acc)
            }
            Value::Object(map) => {
                let uri_fragment = self.options.contains(DiffOptions::JSON_URI_FRAGMENT_ID);
                for (key, value) in map {
                    // Use PHP-compatible URI fragment escaping (`+` for space) so structural
                    // `JsonHash` bytes match `swaggest/json-diff` across all object keys.
                    let escaped = JsonPointer::escape_segment_php_compat(key, uri_fragment);
                    let prop_path_len = path.len().saturating_add(1).saturating_add(escaped.len());
                    self.charge_buf(allocated_bytes, prop_path_len)?;
                    let mut property_path = String::with_capacity(prop_path_len);
                    property_path.push_str(path);
                    property_path.push('/');
                    property_path.push_str(&escaped);

                    let child =
                        self.xor_hash_inner(value, &property_path, depth + 1, budget, allocated_bytes)?;
                    let key_md5 = md5_raw(key.as_bytes());
                    let total_len = property_path.len().saturating_add(16).saturating_add(child.len());
                    self.charge_buf(allocated_bytes, total_len)?;
                    let mut property_hash = Vec::with_capacity(total_len);
                    property_hash.extend_from_slice(property_path.as_bytes());
                    property_hash.extend_from_slice(&key_md5);
                    property_hash.extend_from_slice(&child);
                    php_xor_assign(&mut acc, &property_hash);
                }
                Ok(acc)
            }
        }
    }
}

/// Mirrors PHP's:
/// ```php
/// if (strlen($xorHash) < strlen($rhs)) {
///     $xorHash = str_pad($xorHash, strlen($rhs)); // pads with ASCII space 0x20
/// }
/// $xorHash ^= $rhs; // truncates to min(strlen($xorHash), strlen($rhs))
/// ```
fn php_xor_assign(acc: &mut Vec<u8>, rhs: &[u8]) {
    if acc.len() < rhs.len() {
        acc.resize(rhs.len(), b' ');
    } else if acc.len() > rhs.len() {
        acc.truncate(rhs.len());
    }
    for (a, &b) in acc.iter_mut().zip(rhs.iter()) {
        *a ^= b;
    }
}

/// Mirrors PHP's `(string)$scalar` cast on JSON-decoded scalars.
fn append_php_scalar_string(value: &Value, out: &mut String) {
    match value {
        Value::Null | Value::Bool(false) => {}
        Value::Bool(true) => out.push('1'),
        Value::String(s) => out.push_str(s),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e14 {
                    out.push_str(&format!("{f:.0}"));
                } else {
                    out.push_str(&n.to_string());
                }
            }
        }
        Value::Array(_) | Value::Object(_) => {}
    }
}

/// Pure-Rust RFC 1321 MD5 implementation (16 raw bytes) used exclusively for non-cryptographic
/// `JsonHash::xor_hash` parity with `swaggest/json-diff`.
fn md5_raw(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15,
        21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut msg = Vec::with_capacity(input.len() + 72);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let o = i * 4;
            *word = u32::from_le_bytes([chunk[o], chunk[o + 1], chunk[o + 2], chunk[o + 3]]);
        }

        let mut a = a0;
        let mut b = b0;
        let mut c = c0;
        let mut d = d0;

        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }

        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::md5_raw;

    #[test]
    fn md5_matches_rfc1321_vectors() {
        let hex = |bytes: &[u8]| -> String {
            let mut s = String::with_capacity(bytes.len() * 2);
            for b in bytes {
                s.push_str(&format!("{b:02x}"));
            }
            s
        };
        assert_eq!(hex(&md5_raw(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(&md5_raw(b"a")), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(hex(&md5_raw(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(&md5_raw(b"message digest")),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }
}
