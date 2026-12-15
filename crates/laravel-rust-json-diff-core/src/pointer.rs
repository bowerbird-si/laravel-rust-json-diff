// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 6901 JSON Pointer parsing, formatting, and value lookup/mutation.

use crate::error::{JsonPointerError, LimitError};
use crate::limits::{Limits, measure_value};
use serde_json::{Map, Value};
use std::ops::{BitOr, BitOrAssign};

/// Option bitflags for [`JsonPointer`] operations.
///
/// Mirrors the `JsonPointer::*` constants in `swaggest/json-diff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PointerFlags(u32);

impl PointerFlags {
    /// No flags set.
    pub const NONE: Self = Self(0);

    /// Create missing intermediate objects or arrays along the path
    /// (`JsonPointer::RECURSIVE_KEY_CREATION`).
    pub const RECURSIVE_KEY_CREATION: Self = Self(1);

    /// Disallow converting an empty array `[]` into an object `{}` on non-integer key access
    /// (`JsonPointer::STRICT_MODE`).
    pub const STRICT_MODE: Self = Self(2);

    /// Skip writing when the target already holds a non-null value
    /// (`JsonPointer::SKIP_IF_ISSET`).
    pub const SKIP_IF_ISSET: Self = Self(4);

    /// Accepted for API familiarity with PHP `JsonPointer::TOLERATE_ASSOCIATIVE_ARRAYS`.
    ///
    /// Rust's `serde_json::Value` distinguishes objects from arrays at the type level, so this
    /// flag has no runtime effect.
    pub const TOLERATE_ASSOCIATIVE_ARRAYS: Self = Self(8);

    /// Returns `true` if all bits in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Combines two flag sets.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns the raw PHP-compatible bitmask value.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }
}

impl BitOr for PointerFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOrAssign for PointerFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// RFC 6901 JSON Pointer utilities.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonPointer`.
pub struct JsonPointer;

impl JsonPointer {
    /// Escapes a single path segment for JSON Pointer representation.
    ///
    /// Mirrors `JsonPointer::escapeSegment($key, $isURIFragmentId = false)`.
    /// When `uri_fragment` is `true`, uses PHP `urlencode`-compatible percent-encoding
    /// with `%7E` replaced by `~0` and `%2F` replaced by `~1`.
    #[must_use]
    pub fn escape_segment(key: &str, uri_fragment: bool) -> String {
        if uri_fragment {
            let encoded = php_urlencode(key);
            encoded.replace("%7E", "~0").replace("%2F", "~1")
        } else {
            let mut out = String::with_capacity(key.len());
            for ch in key.chars() {
                match ch {
                    '~' => out.push_str("~0"),
                    '/' => out.push_str("~1"),
                    other => out.push(other),
                }
            }
            out
        }
    }

    /// Builds a JSON Pointer string from unescaped segments.
    ///
    /// Mirrors `JsonPointer::buildPath(array $pathItems, $isURIFragmentId = false)`.
    #[must_use]
    pub fn build_path<S: AsRef<str>>(segments: &[S], uri_fragment: bool) -> String {
        let mut result = String::from(if uri_fragment { "#" } else { "" });
        for seg in segments {
            result.push('/');
            result.push_str(&Self::escape_segment(seg.as_ref(), uri_fragment));
        }
        result
    }

    /// Splits a JSON Pointer string (JSON string `/...` or URI fragment `#/...`) into unescaped
    /// segments using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::splitPath($path)`.
    pub fn split_path(path: &str) -> Result<Vec<String>, JsonPointerError> {
        Self::split_path_with_limits(path, &Limits::default())
    }

    /// Splits a JSON Pointer string into unescaped segments while enforcing `limits`.
    pub fn split_path_with_limits(path: &str, limits: &Limits) -> Result<Vec<String>, JsonPointerError> {
        if path.len() > limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: path.len(),
                limit: limits.max_document_bytes(),
            }
            .into());
        }

        let mut parts = path.split('/');
        let first = parts.next().unwrap_or("");
        let is_uri_fragment = match first {
            "#" => true,
            "" => false,
            _ => {
                return Err(JsonPointerError::InvalidPrefix {
                    path: path.to_owned(),
                });
            }
        };

        let mut segments = Vec::new();
        for raw in parts {
            let next_count = segments.len().saturating_add(1);
            if next_count > limits.max_pointer_segments() {
                return Err(LimitError::PointerSegmentsExceeded {
                    count: next_count,
                    limit: limits.max_pointer_segments(),
                }
                .into());
            }
            let decoded = if is_uri_fragment {
                let url_decoded = php_urldecode(raw);
                unescape_segment(&url_decoded)
            } else {
                unescape_segment(raw)
            };
            segments.push(decoded);
        }

        Ok(segments)
    }

    /// Retrieves a reference to the value at `segments` within `holder` using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::get($holder, $pathItems)`.
    pub fn get<'a, S: AsRef<str>>(holder: &'a Value, segments: &[S]) -> Result<&'a Value, JsonPointerError> {
        Self::get_with_limits(holder, segments, &Limits::default())
    }

    /// Retrieves a reference to the value at `segments` within `holder` while enforcing `limits`.
    pub fn get_with_limits<'a, S: AsRef<str>>(
        holder: &'a Value,
        segments: &[S],
        limits: &Limits,
    ) -> Result<&'a Value, JsonPointerError> {
        if segments.len() > limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: segments.len(),
                limit: limits.max_pointer_segments(),
            }
            .into());
        }
        if segments.len() > limits.max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: limits.max_depth(),
            }
            .into());
        }

        let mut current = holder;
        for seg in segments {
            let key = seg.as_ref();
            match current {
                Value::Object(map) => {
                    current = map
                        .get(key)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                }
                Value::Array(arr) => {
                    let idx = parse_canonical_array_index(key)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                    current = arr
                        .get(idx)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                }
                _ => {
                    return Err(JsonPointerError::KeyNotFound { key: key.to_owned() });
                }
            }
        }
        Ok(current)
    }

    /// Retrieves a reference to the value at RFC 6901 `pointer` using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::getByPointer($holder, $pointer)`.
    pub fn get_by_pointer<'a>(holder: &'a Value, pointer: &str) -> Result<&'a Value, JsonPointerError> {
        Self::get_by_pointer_with_limits(holder, pointer, &Limits::default())
    }

    /// Retrieves a reference to the value at RFC 6901 `pointer` while enforcing `limits`.
    pub fn get_by_pointer_with_limits<'a>(
        holder: &'a Value,
        pointer: &str,
        limits: &Limits,
    ) -> Result<&'a Value, JsonPointerError> {
        let segments = Self::split_path_with_limits(pointer, limits)?;
        Self::get_with_limits(holder, &segments, limits)
    }

    /// Inserts or sets `value` at `segments` in `holder` using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::add(&$holder, $pathItems, $value, $flags)`.
    pub fn add<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        value: Value,
        flags: PointerFlags,
    ) -> Result<(), JsonPointerError> {
        Self::add_with_limits(holder, segments, value, flags, &Limits::default())
    }

    /// Inserts or sets `value` at `segments` in `holder` while enforcing `limits`.
    pub fn add_with_limits<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        value: Value,
        flags: PointerFlags,
        limits: &Limits,
    ) -> Result<(), JsonPointerError> {
        if segments.len() > limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: segments.len(),
                limit: limits.max_pointer_segments(),
            }
            .into());
        }
        let val_metrics = measure_value(&value, limits)?;
        if segments.len().saturating_add(val_metrics.depth) > limits.max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: limits.max_depth(),
            }
            .into());
        }

        add_recursive(holder, segments, value, flags)
    }

    /// Removes and returns the value at `segments` in `holder` using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::remove(&$holder, $pathItems, $flags)`.
    pub fn remove<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        flags: PointerFlags,
    ) -> Result<Value, JsonPointerError> {
        Self::remove_with_limits(holder, segments, flags, &Limits::default())
    }

    /// Removes and returns the value at `segments` in `holder` while enforcing `limits`.
    pub fn remove_with_limits<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        _flags: PointerFlags,
        limits: &Limits,
    ) -> Result<Value, JsonPointerError> {
        if segments.len() > limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: segments.len(),
                limit: limits.max_pointer_segments(),
            }
            .into());
        }
        if segments.len() > limits.max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: limits.max_depth(),
            }
            .into());
        }

        if segments.is_empty() {
            return Ok(holder.clone());
        }

        let mut current = holder;
        let last_idx = segments.len() - 1;

        for seg in &segments[..last_idx] {
            let key = seg.as_ref();
            match current {
                Value::Object(map) => {
                    current = map
                        .get_mut(key)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                }
                Value::Array(arr) => {
                    let idx = parse_canonical_array_index(key)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                    current = arr
                        .get_mut(idx)
                        .ok_or_else(|| JsonPointerError::KeyNotFound { key: key.to_owned() })?;
                }
                _ => {
                    return Err(JsonPointerError::KeyNotFound { key: key.to_owned() });
                }
            }
        }

        let leaf_key = segments[last_idx].as_ref();
        match current {
            Value::Object(map) => map
                .shift_remove(leaf_key)
                .ok_or_else(|| JsonPointerError::KeyNotFound {
                    key: leaf_key.to_owned(),
                }),
            Value::Array(arr) => {
                let idx =
                    parse_canonical_array_index(leaf_key).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: leaf_key.to_owned(),
                    })?;
                if idx >= arr.len() {
                    return Err(JsonPointerError::KeyNotFound {
                        key: leaf_key.to_owned(),
                    });
                }
                Ok(arr.remove(idx))
            }
            _ => Err(JsonPointerError::KeyNotFound {
                key: leaf_key.to_owned(),
            }),
        }
    }
}

/// Unescapes `~1` -> `/` then `~0` -> `~` per RFC 6901 §4.
fn unescape_segment(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

fn add_recursive<S: AsRef<str>>(
    current: &mut Value,
    segments: &[S],
    value: Value,
    flags: PointerFlags,
) -> Result<(), JsonPointerError> {
    let recursive = flags.contains(PointerFlags::RECURSIVE_KEY_CREATION);
    let strict = flags.contains(PointerFlags::STRICT_MODE);
    let skip_if_isset = flags.contains(PointerFlags::SKIP_IF_ISSET);

    let Some((first, rest)) = segments.split_first() else {
        if skip_if_isset && !current.is_null() {
            return Ok(());
        }
        *current = value;
        return Ok(());
    };

    let key = first.as_ref();
    let is_last = rest.is_empty();

    match current {
        Value::Object(map) => {
            if is_last {
                if skip_if_isset
                    && let Some(existing) = map.get(key)
                    && !existing.is_null()
                {
                    return Ok(());
                }
                map.insert(key.to_owned(), value);
                return Ok(());
            }

            if !map.contains_key(key) {
                if recursive {
                    map.insert(key.to_owned(), Value::Null);
                } else {
                    return Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() });
                }
            } else if !recursive && let Some(Value::Null) = map.get(key) {
                return Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() });
            }

            let next = map
                .get_mut(key)
                .ok_or_else(|| JsonPointerError::NonExistentPathItem { key: key.to_owned() })?;
            add_recursive(next, rest, value, flags)
        }
        Value::Null => {
            if !recursive {
                return Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() });
            }
            if key == "0" {
                let mut arr = Vec::with_capacity(1);
                if is_last {
                    arr.push(value);
                    *current = Value::Array(arr);
                    return Ok(());
                }
                arr.push(Value::Null);
                *current = Value::Array(arr);
                if let Value::Array(a) = current {
                    add_recursive(&mut a[0], rest, value, flags)?;
                }
                Ok(())
            } else {
                let mut map = Map::new();
                if is_last {
                    map.insert(key.to_owned(), value);
                    *current = Value::Object(map);
                    return Ok(());
                }
                map.insert(key.to_owned(), Value::Null);
                *current = Value::Object(map);
                if let Value::Object(m) = current
                    && let Some(next) = m.get_mut(key)
                {
                    add_recursive(next, rest, value, flags)?;
                }
                Ok(())
            }
        }
        Value::Array(arr) => {
            // PHP empty-array coercion when not in STRICT_MODE.
            if arr.is_empty() && !strict && key != "-" && parse_array_index_checked(key).is_err() {
                if is_last {
                    let mut map = Map::new();
                    map.insert(key.to_owned(), value);
                    *current = Value::Object(map);
                    return Ok(());
                }
                if !recursive {
                    return Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() });
                }
                let mut map = Map::new();
                map.insert(key.to_owned(), Value::Null);
                *current = Value::Object(map);
                if let Value::Object(m) = current
                    && let Some(next) = m.get_mut(key)
                {
                    add_recursive(next, rest, value, flags)?;
                }
                return Ok(());
            }

            if key == "-" {
                if is_last {
                    arr.push(value);
                    return Ok(());
                }
                arr.push(Value::Null);
                let idx = arr.len() - 1;
                return add_recursive(&mut arr[idx], rest, value, flags);
            }

            let idx = parse_array_index_checked(key)?;

            if idx > arr.len() {
                if recursive {
                    // Mirror PHP sparse array encoding as a JSON object without allocating gaps.
                    let mut map = Map::with_capacity(arr.len().saturating_add(1));
                    for (i, elem) in arr.drain(..).enumerate() {
                        map.insert(i.to_string(), elem);
                    }
                    if is_last {
                        map.insert(key.to_owned(), value);
                        *current = Value::Object(map);
                        return Ok(());
                    }
                    map.insert(key.to_owned(), Value::Null);
                    *current = Value::Object(map);
                    if let Value::Object(m) = current
                        && let Some(next) = m.get_mut(key)
                    {
                        add_recursive(next, rest, value, flags)?;
                    }
                    return Ok(());
                }
                return Err(JsonPointerError::IndexOutOfBounds {
                    index: idx,
                    len: arr.len(),
                });
            }

            if is_last {
                if idx < arr.len() {
                    if skip_if_isset && !arr[idx].is_null() {
                        return Ok(());
                    }
                    arr.insert(idx, value);
                } else {
                    arr.push(value);
                }
                return Ok(());
            }

            if idx == arr.len() {
                if recursive {
                    arr.push(Value::Null);
                } else {
                    return Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() });
                }
            }

            add_recursive(&mut arr[idx], rest, value, flags)
        }
        _ => {
            if is_last {
                Err(JsonPointerError::InvalidArrayIndex { key: key.to_owned() })
            } else {
                Err(JsonPointerError::NonExistentPathItem { key: key.to_owned() })
            }
        }
    }
}

/// Parses an RFC 6901 canonical array index (`"0"` or `[1-9][0-9]*`).
pub(crate) fn parse_canonical_array_index(seg: &str) -> Option<usize> {
    if seg == "0" {
        return Some(0);
    }
    let bytes = seg.as_bytes();
    if bytes.is_empty() || !matches!(bytes[0], b'1'..=b'9') {
        return None;
    }
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    seg.parse::<usize>().ok()
}

/// Parses an array index, distinguishing negative integers from other invalid segments to match
/// `swaggest/json-diff`'s error messages.
fn parse_array_index_checked(seg: &str) -> Result<usize, JsonPointerError> {
    if let Some(rest) = seg.strip_prefix('-')
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(JsonPointerError::NegativeIndex { key: seg.to_owned() });
    }
    parse_canonical_array_index(seg)
        .ok_or_else(|| JsonPointerError::InvalidArrayIndex { key: seg.to_owned() })
}

/// Mirrors PHP's `urlencode`: unreserved `A-Za-z0-9-_.` stay literal, `' '` becomes `'+'`,
/// all other bytes become uppercase `%XX`.
fn php_urlencode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 0x0F)]));
            }
        }
    }
    out
}

/// Mirrors PHP's `urldecode`: `'+'` becomes `' '`, `%XX` hex pairs decode to raw bytes.
fn php_urldecode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
