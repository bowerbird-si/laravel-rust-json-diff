// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Configurable resource limits, streaming JSON deserialization, iterative value measurement,
//! iterative value dropping, and exact RFC 6902 equality checks.

use crate::error::{Error, LimitError};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

/// Hard implementation-safe recursion ceiling enforced regardless of caller configuration.
pub const HARD_MAX_DEPTH: usize = 256;

/// Default maximum nesting depth for JSON documents, pointers, diffs, and patches.
pub const DEFAULT_MAX_DEPTH: usize = 64;

/// Default maximum JSON document size in bytes (4 MiB).
pub const DEFAULT_MAX_DOCUMENT_BYTES: usize = 4 * 1024 * 1024;

/// Default maximum total JSON nodes (scalars, array elements, object entries).
pub const DEFAULT_MAX_NODES: usize = 100_000;

/// Default maximum number of operations in a [`crate::JsonPatch`].
pub const DEFAULT_MAX_PATCH_OPS: usize = 10_000;

/// Default maximum number of segments in a JSON Pointer.
pub const DEFAULT_MAX_POINTER_SEGMENTS: usize = 64;

/// Default compiled size and source byte limit for [`crate::JsonValueReplace`] path filter regexes (64 KiB).
pub const DEFAULT_MAX_REGEX_SIZE: usize = 64 * 1024;

/// Default cumulative work step budget per top-level operation.
pub const DEFAULT_MAX_WORK_STEPS: usize = 1_000_000;

/// Resource limits enforced on untrusted JSON documents, pointers, and patches.
///
/// Use [`Limits::default`] for safe production defaults, and builder methods such as
/// [`Limits::with_max_depth`] to adjust individual bounds. Depth is always capped at
/// [`HARD_MAX_DEPTH`] (`256`) so an operator misconfiguration cannot cause a stack overflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    max_depth: usize,
    max_document_bytes: usize,
    max_nodes: usize,
    max_patch_ops: usize,
    max_pointer_segments: usize,
    max_regex_size: usize,
    max_work_steps: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self::new()
    }
}

impl Limits {
    /// Creates a new `Limits` initialized to the default safe bounds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_document_bytes: DEFAULT_MAX_DOCUMENT_BYTES,
            max_nodes: DEFAULT_MAX_NODES,
            max_patch_ops: DEFAULT_MAX_PATCH_OPS,
            max_pointer_segments: DEFAULT_MAX_POINTER_SEGMENTS,
            max_regex_size: DEFAULT_MAX_REGEX_SIZE,
            max_work_steps: DEFAULT_MAX_WORK_STEPS,
        }
    }

    /// Sets the maximum nesting depth (clamped at [`HARD_MAX_DEPTH`] during enforcement).
    #[must_use]
    pub const fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Sets the maximum document byte size (both raw JSON input and compact serialized output).
    #[must_use]
    pub const fn with_max_document_bytes(mut self, max_document_bytes: usize) -> Self {
        self.max_document_bytes = max_document_bytes;
        self
    }

    /// Sets the maximum total JSON node count.
    #[must_use]
    pub const fn with_max_nodes(mut self, max_nodes: usize) -> Self {
        self.max_nodes = max_nodes;
        self
    }

    /// Sets the maximum number of operations in a [`crate::JsonPatch`].
    #[must_use]
    pub const fn with_max_patch_ops(mut self, max_patch_ops: usize) -> Self {
        self.max_patch_ops = max_patch_ops;
        self
    }

    /// Sets the maximum number of segments allowed in a JSON Pointer.
    #[must_use]
    pub const fn with_max_pointer_segments(mut self, max_pointer_segments: usize) -> Self {
        self.max_pointer_segments = max_pointer_segments;
        self
    }

    /// Sets the compiled size and pattern source byte limit for [`crate::JsonValueReplace`] regexes.
    #[must_use]
    pub const fn with_max_regex_size(mut self, max_regex_size: usize) -> Self {
        self.max_regex_size = max_regex_size;
        self
    }

    /// Sets the maximum cumulative work steps charged during a single operation.
    #[must_use]
    pub const fn with_max_work_steps(mut self, max_work_steps: usize) -> Self {
        self.max_work_steps = max_work_steps;
        self
    }

    /// Returns the configured maximum nesting depth.
    #[must_use]
    pub const fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Returns the effective maximum nesting depth clamped to [`HARD_MAX_DEPTH`].
    #[must_use]
    pub const fn effective_max_depth(&self) -> usize {
        if self.max_depth < HARD_MAX_DEPTH {
            self.max_depth
        } else {
            HARD_MAX_DEPTH
        }
    }

    /// Returns the maximum document byte size.
    #[must_use]
    pub const fn max_document_bytes(&self) -> usize {
        self.max_document_bytes
    }

    /// Returns the maximum JSON node count.
    #[must_use]
    pub const fn max_nodes(&self) -> usize {
        self.max_nodes
    }

    /// Returns the maximum JSON Patch operation count.
    #[must_use]
    pub const fn max_patch_ops(&self) -> usize {
        self.max_patch_ops
    }

    /// Returns the maximum JSON Pointer segment count.
    #[must_use]
    pub const fn max_pointer_segments(&self) -> usize {
        self.max_pointer_segments
    }

    /// Returns the maximum regex pattern/compiled size in bytes.
    #[must_use]
    pub const fn max_regex_size(&self) -> usize {
        self.max_regex_size
    }

    /// Returns the maximum cumulative work steps per call.
    #[must_use]
    pub const fn max_work_steps(&self) -> usize {
        self.max_work_steps
    }

    /// Parses a JSON string while enforcing byte size, depth, and node limits **during**
    /// deserialization so oversized or deeply nested JSON fails before constructing a full tree.
    pub fn parse_json_str(&self, input: &str) -> Result<Value, Error> {
        self.parse_json_slice(input.as_bytes())
    }

    /// Parses JSON bytes while enforcing byte size, depth, and node limits **during**
    /// deserialization.
    pub fn parse_json_slice(&self, input: &[u8]) -> Result<Value, Error> {
        if input.len() > self.max_document_bytes {
            return Err(LimitError::DocumentBytesExceeded {
                size: input.len(),
                limit: self.max_document_bytes,
            }
            .into());
        }

        let mut de = serde_json::Deserializer::from_slice(input);
        let mut state = StreamBudget {
            limits: *self,
            nodes: 0,
            bytes: 0,
            limit_err: None,
        };
        let seed = BoundedValueSeed {
            state: &mut state,
            depth: 0,
        };
        match seed.deserialize(&mut de) {
            Ok(value) => {
                if let Err(e) = de.end() {
                    drop_value_iteratively(value);
                    return Err(Error::Json(e));
                }
                Ok(value)
            }
            Err(de_err) => {
                if let Some(limit_err) = state.limit_err {
                    Err(Error::LimitExceeded(limit_err))
                } else {
                    Err(Error::Json(de_err))
                }
            }
        }
    }

    /// Validates that a pre-parsed `value` obeys `max_depth`, `max_nodes`, and `max_document_bytes`
    /// using an explicit iterator-frame stack (no recursion and no eager child enqueueing).
    pub fn validate_value(&self, value: &Value) -> Result<ValueMetrics, LimitError> {
        measure_value(value, self)
    }
}

/// Measured structural metrics of a [`Value`] subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueMetrics {
    /// Number of JSON nodes (scalars, arrays, objects, and their descendants).
    pub nodes: usize,
    /// Exact compact serialized JSON size in bytes (including string escaping).
    pub estimated_bytes: usize,
    /// Maximum nesting depth relative to the measured root (0 for a scalar or empty container).
    pub depth: usize,
}

/// Tracks cumulative work steps within a single operation against [`Limits::max_work_steps`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct WorkBudget {
    used: usize,
    limit: usize,
}

impl WorkBudget {
    pub(crate) const fn new(limits: &Limits) -> Self {
        Self {
            used: 0,
            limit: limits.max_work_steps(),
        }
    }

    pub(crate) fn charge(&mut self, steps: usize) -> Result<(), LimitError> {
        let next = self.used.saturating_add(steps);
        if next > self.limit {
            return Err(LimitError::WorkBudgetExceeded {
                steps: next,
                limit: self.limit,
            });
        }
        self.used = next;
        Ok(())
    }
}

/// Drops a potentially deeply nested owned [`Value`] iteratively using an explicit heap stack so
/// rejecting or overwriting an untrusted value never causes a call-stack overflow.
pub(crate) fn drop_value_iteratively(value: Value) {
    if !matches!(value, Value::Array(_) | Value::Object(_)) {
        return;
    }
    let mut stack = vec![value];
    while let Some(current) = stack.pop() {
        match current {
            Value::Array(items) => {
                for item in items {
                    if matches!(item, Value::Array(_) | Value::Object(_)) {
                        stack.push(item);
                    }
                }
            }
            Value::Object(map) => {
                for (_, val) in map {
                    if matches!(val, Value::Array(_) | Value::Object(_)) {
                        stack.push(val);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Computes exact compact JSON serialized length of a string literal including quotes and escapes.
pub(crate) fn escaped_json_str_len(s: &str) -> usize {
    let mut len: usize = 2; // opening and closing quotes
    for b in s.bytes() {
        let add = match b {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6, // \u00XX
            _ => 1,
        };
        len = len.saturating_add(add);
    }
    len
}

/// Computes exact compact JSON byte length of a scalar value (or container punctuation `2`).
fn scalar_compact_bytes(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(true) => 4,
        Value::Bool(false) => 5,
        Value::Number(n) => n.to_string().len(),
        Value::String(s) => escaped_json_str_len(s),
        Value::Array(_) | Value::Object(_) => 2,
    }
}

enum MeasureFrame<'a> {
    Array {
        iter: std::slice::Iter<'a, Value>,
        child_depth: usize,
        first: bool,
    },
    Object {
        iter: serde_json::map::Iter<'a>,
        child_depth: usize,
        first: bool,
    },
}

struct MeasureAcc {
    nodes: usize,
    estimated_bytes: usize,
    max_seen_depth: usize,
    max_depth: usize,
    max_nodes: usize,
    max_bytes: usize,
}

impl MeasureAcc {
    fn visit<'a>(
        &mut self,
        v: &'a Value,
        depth: usize,
        frames: &mut Vec<MeasureFrame<'a>>,
    ) -> Result<(), LimitError> {
        if depth > self.max_depth {
            return Err(LimitError::DepthExceeded {
                limit: self.max_depth,
            });
        }
        if depth > self.max_seen_depth {
            self.max_seen_depth = depth;
        }
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > self.max_nodes {
            return Err(LimitError::NodesExceeded {
                nodes: self.nodes,
                limit: self.max_nodes,
            });
        }
        self.charge_bytes(scalar_compact_bytes(v))?;
        match v {
            Value::Array(items) if !items.is_empty() => {
                let child_depth = depth.saturating_add(1);
                if child_depth > self.max_depth {
                    return Err(LimitError::DepthExceeded {
                        limit: self.max_depth,
                    });
                }
                frames.push(MeasureFrame::Array {
                    iter: items.iter(),
                    child_depth,
                    first: true,
                });
            }
            Value::Object(map) if !map.is_empty() => {
                let child_depth = depth.saturating_add(1);
                if child_depth > self.max_depth {
                    return Err(LimitError::DepthExceeded {
                        limit: self.max_depth,
                    });
                }
                frames.push(MeasureFrame::Object {
                    iter: map.iter(),
                    child_depth,
                    first: true,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn charge_bytes(&mut self, add: usize) -> Result<(), LimitError> {
        self.estimated_bytes = self.estimated_bytes.saturating_add(add);
        if self.estimated_bytes > self.max_bytes {
            return Err(LimitError::DocumentBytesExceeded {
                size: self.estimated_bytes,
                limit: self.max_bytes,
            });
        }
        Ok(())
    }
}

/// Iteratively measures a [`Value`] subtree using iterator frames (never pushing all children
/// of a wide container at once) and exact compact JSON byte counting.
pub(crate) fn measure_value(value: &Value, limits: &Limits) -> Result<ValueMetrics, LimitError> {
    let mut acc = MeasureAcc {
        nodes: 0,
        estimated_bytes: 0,
        max_seen_depth: 0,
        max_depth: limits.effective_max_depth(),
        max_nodes: limits.max_nodes(),
        max_bytes: limits.max_document_bytes(),
    };
    let mut frames: Vec<MeasureFrame<'_>> = Vec::with_capacity(16);
    acc.visit(value, 0, &mut frames)?;

    while let Some(frame) = frames.last_mut() {
        let next_item: Option<(&Value, usize, usize)> = match frame {
            MeasureFrame::Array {
                iter,
                child_depth,
                first,
            } => {
                if let Some(elem) = iter.next() {
                    let comma = usize::from(!*first);
                    *first = false;
                    Some((elem, *child_depth, comma))
                } else {
                    None
                }
            }
            MeasureFrame::Object {
                iter,
                child_depth,
                first,
            } => {
                if let Some((k, v)) = iter.next() {
                    let comma = usize::from(!*first);
                    *first = false;
                    let overhead = comma.saturating_add(escaped_json_str_len(k)).saturating_add(1);
                    Some((v, *child_depth, overhead))
                } else {
                    None
                }
            }
        };

        if let Some((child, child_depth, overhead)) = next_item {
            acc.charge_bytes(overhead)?;
            acc.visit(child, child_depth, &mut frames)?;
        } else {
            frames.pop();
        }
    }

    Ok(ValueMetrics {
        nodes: acc.nodes,
        estimated_bytes: acc.estimated_bytes,
        depth: acc.max_seen_depth,
    })
}

/// Checks whether replacing `removed` with `added` (plus `extra_bytes` for key/comma overhead)
/// at `target_depth` stays within `limits`, returning the updated net [`ValueMetrics`].
pub(crate) fn check_delta(
    base: ValueMetrics,
    removed: Option<ValueMetrics>,
    added: ValueMetrics,
    extra_bytes: usize,
    target_depth: usize,
    limits: &Limits,
) -> Result<ValueMetrics, LimitError> {
    let max_depth = limits.effective_max_depth();
    let projected_depth = target_depth.saturating_add(added.depth);
    if projected_depth > max_depth {
        return Err(LimitError::DepthExceeded { limit: max_depth });
    }

    let rem_nodes = removed.map_or(0, |m| m.nodes);
    let rem_bytes = removed.map_or(0, |m| m.estimated_bytes);

    let projected_nodes = base.nodes.saturating_sub(rem_nodes).saturating_add(added.nodes);
    if projected_nodes > limits.max_nodes() {
        return Err(LimitError::NodesExceeded {
            nodes: projected_nodes,
            limit: limits.max_nodes(),
        });
    }

    let projected_bytes = base
        .estimated_bytes
        .saturating_sub(rem_bytes)
        .saturating_add(added.estimated_bytes)
        .saturating_add(extra_bytes);
    if projected_bytes > limits.max_document_bytes() {
        return Err(LimitError::DocumentBytesExceeded {
            size: projected_bytes,
            limit: limits.max_document_bytes(),
        });
    }

    Ok(ValueMetrics {
        nodes: projected_nodes,
        estimated_bytes: projected_bytes,
        depth: base.depth.max(projected_depth),
    })
}

/// Exact mathematical equality of two JSON [`Number`] values per RFC 6902 §4.6 without precision
/// loss from casting 64-bit integers through `f64`.
pub(crate) fn rfc_numbers_equal(a: &Number, b: &Number) -> bool {
    if let (Some(ia), Some(ib)) = (a.as_i64(), b.as_i64()) {
        return ia == ib;
    }
    if let (Some(ua), Some(ub)) = (a.as_u64(), b.as_u64()) {
        return ua == ub;
    }
    // Negative i64 vs u64 can never be equal; non-negative i64 is already covered by as_u64().
    if (a.as_i64().is_some() || a.as_u64().is_some()) && (b.as_i64().is_some() || b.as_u64().is_some()) {
        return false;
    }

    // One or both are floats.
    match (
        a.as_i64(),
        a.as_u64(),
        a.as_f64(),
        b.as_i64(),
        b.as_u64(),
        b.as_f64(),
    ) {
        (None, None, Some(fa), None, None, Some(fb)) => fa == fb,
        (Some(ia), _, _, None, None, Some(fb)) => i64_equals_f64(ia, fb),
        (None, Some(ua), _, None, None, Some(fb)) => u64_equals_f64(ua, fb),
        (None, None, Some(fa), Some(ib), _, _) => i64_equals_f64(ib, fa),
        (None, None, Some(fa), None, Some(ub), _) => u64_equals_f64(ub, fa),
        _ => false,
    }
}

/// Exact equality between an `i64` and an `f64` with zero rounding error.
fn i64_equals_f64(i: i64, f: f64) -> bool {
    if !f.is_finite() || f.fract() != 0.0 {
        return false;
    }
    // f64 range of exact i64 values: [-2^63, 2^63)
    // Note: -(2^63) == -9223372036854775808.0 is exact in f64; +(2^63) == 9223372036854775808.0 is outside i64.
    const MIN_I64_F64: f64 = -9_223_372_036_854_775_808.0; // -2^63 (exact)
    const MAX_I64_EXCL_F64: f64 = 9_223_372_036_854_775_808.0; // +2^63 (exact)
    if !(MIN_I64_F64..MAX_I64_EXCL_F64).contains(&f) {
        return false;
    }
    // Every finite integral f64 in [-2^63, 2^63) converts losslessly to i64!
    let fi = f as i64;
    fi == i
}

/// Exact equality between a `u64` and an `f64` with zero rounding error.
fn u64_equals_f64(u: u64, f: f64) -> bool {
    if !f.is_finite() || f.fract() != 0.0 || f < 0.0 {
        return false;
    }
    const MAX_U64_EXCL_F64: f64 = 18_446_744_073_709_551_616.0; // 2^64 (exact)
    if f >= MAX_U64_EXCL_F64 {
        return false;
    }
    // Every finite integral f64 in [0, 2^64) converts losslessly to u64!
    let fu = f as u64;
    fu == u
}

/// Iteratively clones a [`serde_json::Value`] without call-stack recursion so deeply nested
/// pre-parsed values cannot trigger a stack overflow when cloned or exported.
pub(crate) fn clone_value_iteratively(root: &Value) -> Value {
    enum Frame<'a> {
        Array {
            iter: std::slice::Iter<'a, Value>,
            out: Vec<Value>,
        },
        Object {
            iter: serde_json::map::Iter<'a>,
            out: Map<String, Value>,
            pending_key: Option<String>,
        },
    }

    fn start_value(v: &Value) -> Result<Value, Frame<'_>> {
        match v {
            Value::Null => Ok(Value::Null),
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) => Ok(Value::Number(n.clone())),
            Value::String(s) => Ok(Value::String(s.clone())),
            Value::Array(arr) => Err(Frame::Array {
                iter: arr.iter(),
                out: Vec::with_capacity(arr.len()),
            }),
            Value::Object(map) => Err(Frame::Object {
                iter: map.iter(),
                out: Map::with_capacity(map.len()),
                pending_key: None,
            }),
        }
    }

    let mut stack: Vec<Frame<'_>> = Vec::new();
    let mut completed = match start_value(root) {
        Ok(scalar) => return scalar,
        Err(frame) => {
            stack.push(frame);
            None
        }
    };

    loop {
        if let Some(val) = completed.take() {
            match stack.last_mut() {
                Some(Frame::Array { out, .. }) => out.push(val),
                Some(Frame::Object { out, pending_key, .. }) => {
                    if let Some(k) = pending_key.take() {
                        out.insert(k, val);
                    }
                }
                None => return val,
            }
        }

        let Some(top) = stack.last_mut() else {
            return Value::Null;
        };

        let next_child: Option<&Value> = match top {
            Frame::Array { iter, .. } => iter.next(),
            Frame::Object {
                iter, pending_key, ..
            } => iter.next().map(|(k, v)| {
                *pending_key = Some(k.clone());
                v
            }),
        };

        if let Some(child) = next_child {
            match start_value(child) {
                Ok(scalar) => completed = Some(scalar),
                Err(frame) => stack.push(frame),
            }
        } else if let Some(done) = stack.pop() {
            completed = Some(match done {
                Frame::Array { out, .. } => Value::Array(out),
                Frame::Object { out, .. } => Value::Object(out),
            });
        }
    }
}

/// Borrowed, iterative, type-aware JSON equality check bounded by `limits` and `budget`.
///
/// - `Object` and `Array` are never equal (even when both are empty).
/// - Arrays are compared positionally; objects are compared by member name regardless of key order.
/// - When `exact_rfc_numbers` is `true`, parsed `serde_json::Number` values (64-bit integers and
///   IEEE 754 `f64` floats) compare by mathematical value without rounding 64-bit integers through
///   `f64` (`1 == 1.0`, `2^53 + 1 != 2^53`). When `false`, integer and float types are
///   distinguished like PHP `===`.
pub(crate) fn json_values_equal(
    a: &Value,
    b: &Value,
    exact_rfc_numbers: bool,
    limits: &Limits,
    budget: &mut WorkBudget,
) -> Result<bool, LimitError> {
    let max_depth = limits.effective_max_depth();
    let mut stack: Vec<(&Value, &Value, usize)> = Vec::with_capacity(16);
    stack.push((a, b, 0));

    while let Some((lhs, rhs, depth)) = stack.pop() {
        if depth > max_depth {
            return Err(LimitError::DepthExceeded { limit: max_depth });
        }
        budget.charge(1)?;

        match (lhs, rhs) {
            (Value::Null, Value::Null) => {}
            (Value::Bool(x), Value::Bool(y)) => {
                if x != y {
                    return Ok(false);
                }
            }
            (Value::String(x), Value::String(y)) => {
                if x != y {
                    return Ok(false);
                }
            }
            (Value::Number(x), Value::Number(y)) => {
                let eq = if exact_rfc_numbers {
                    rfc_numbers_equal(x, y)
                } else if let (Some(ix), Some(iy)) = (x.as_i64(), y.as_i64()) {
                    ix == iy
                } else if let (Some(ux), Some(uy)) = (x.as_u64(), y.as_u64()) {
                    ux == uy
                } else if x.is_f64() && y.is_f64() {
                    x.as_f64() == y.as_f64()
                } else {
                    false
                };
                if !eq {
                    return Ok(false);
                }
            }
            (Value::Array(xs), Value::Array(ys)) => {
                if xs.len() != ys.len() {
                    return Ok(false);
                }
                let next_depth = depth.saturating_add(1);
                if !xs.is_empty() && next_depth > max_depth {
                    return Err(LimitError::DepthExceeded { limit: max_depth });
                }
                for (x, y) in xs.iter().zip(ys.iter()) {
                    stack.push((x, y, next_depth));
                }
            }
            (Value::Object(xm), Value::Object(ym)) => {
                if xm.len() != ym.len() {
                    return Ok(false);
                }
                let next_depth = depth.saturating_add(1);
                if !xm.is_empty() && next_depth > max_depth {
                    return Err(LimitError::DepthExceeded { limit: max_depth });
                }
                for (k, xv) in xm {
                    let Some(yv) = ym.get(k) else {
                        return Ok(false);
                    };
                    stack.push((xv, yv, next_depth));
                }
            }
            _ => return Ok(false),
        }
    }

    Ok(true)
}

// ---------------------------------------------------------------------------
// Streaming bounded JSON deserializer
// ---------------------------------------------------------------------------

struct StreamBudget {
    limits: Limits,
    nodes: usize,
    bytes: usize,
    limit_err: Option<LimitError>,
}

impl StreamBudget {
    fn charge_node<E: serde::de::Error>(&mut self, own_bytes: usize) -> Result<(), E> {
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > self.limits.max_nodes() {
            let err = LimitError::NodesExceeded {
                nodes: self.nodes,
                limit: self.limits.max_nodes(),
            };
            let msg = err.to_string();
            self.limit_err = Some(err);
            return Err(E::custom(msg));
        }
        self.charge_bytes(own_bytes)
    }

    fn charge_bytes<E: serde::de::Error>(&mut self, add: usize) -> Result<(), E> {
        self.bytes = self.bytes.saturating_add(add);
        if self.bytes > self.limits.max_document_bytes() {
            let err = LimitError::DocumentBytesExceeded {
                size: self.bytes,
                limit: self.limits.max_document_bytes(),
            };
            let msg = err.to_string();
            self.limit_err = Some(err);
            return Err(E::custom(msg));
        }
        Ok(())
    }

    fn check_depth<E: serde::de::Error>(&mut self, depth: usize) -> Result<(), E> {
        let max_depth = self.limits.effective_max_depth();
        if depth > max_depth {
            let err = LimitError::DepthExceeded { limit: max_depth };
            let msg = err.to_string();
            self.limit_err = Some(err);
            return Err(E::custom(msg));
        }
        Ok(())
    }
}

struct BoundedValueSeed<'a> {
    state: &'a mut StreamBudget,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for BoundedValueSeed<'_> {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        self.state.check_depth::<D::Error>(self.depth)?;
        deserializer.deserialize_any(BoundedValueVisitor {
            state: self.state,
            depth: self.depth,
        })
    }
}

struct BoundedValueVisitor<'a> {
    state: &'a mut StreamBudget,
    depth: usize,
}

impl<'de> Visitor<'de> for BoundedValueVisitor<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
        self.state.charge_node(if v { 4 } else { 5 })?;
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
        let num = Number::from(v);
        self.state.charge_node(num.to_string().len())?;
        Ok(Value::Number(num))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
        let num = Number::from(v);
        self.state.charge_node(num.to_string().len())?;
        Ok(Value::Number(num))
    }

    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
        let Some(num) = Number::from_f64(v) else {
            return Err(E::custom("non-finite JSON float"));
        };
        self.state.charge_node(num.to_string().len())?;
        Ok(Value::Number(num))
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
        self.state.charge_node(escaped_json_str_len(v))?;
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
        self.state.charge_node(escaped_json_str_len(&v))?;
        Ok(Value::String(v))
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        self.state.charge_node(4)?;
        Ok(Value::Null)
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        self.state.charge_node(4)?;
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        self.state.charge_node(2)?;
        let child_depth = self.depth.saturating_add(1);
        let mut items = Vec::new();
        let mut first = true;
        while let Some(elem) = seq.next_element_seed(BoundedValueSeed {
            state: self.state,
            depth: child_depth,
        })? {
            if !first {
                self.state.charge_bytes(1)?;
            }
            first = false;
            items.push(elem);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        self.state.charge_node(2)?;
        let child_depth = self.depth.saturating_add(1);
        let mut obj = Map::new();
        let mut first = true;
        while let Some(key) = map.next_key::<String>()? {
            let overhead = usize::from(!first)
                .saturating_add(escaped_json_str_len(&key))
                .saturating_add(1);
            first = false;
            self.state.charge_bytes(overhead)?;
            let val = map.next_value_seed(BoundedValueSeed {
                state: self.state,
                depth: child_depth,
            })?;
            obj.insert(key, val);
        }
        Ok(Value::Object(obj))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rfc_number_equality_avoids_i64_f64_precision_loss() {
        // 2^53 + 1 == 9007199254740993 cannot be represented exactly as f64 (rounds to 2^53).
        let big_int: Number = serde_json::from_str("9007199254740993").unwrap();
        let near_f64: Number = serde_json::from_str("9007199254740992.0").unwrap();
        assert!(!rfc_numbers_equal(&big_int, &near_f64));

        // Exact mathematical equality between int and float.
        assert!(rfc_numbers_equal(
            &serde_json::from_str("1").unwrap(),
            &serde_json::from_str("1.0").unwrap()
        ));
        assert!(rfc_numbers_equal(
            &serde_json::from_str("0").unwrap(),
            &serde_json::from_str("-0.0").unwrap()
        ));
        assert!(rfc_numbers_equal(
            &serde_json::from_str("-9223372036854775808").unwrap(),
            &serde_json::from_str("-9223372036854775808.0").unwrap()
        ));
    }

    #[test]
    fn json_values_equal_distinguishes_empty_object_and_empty_array() {
        let limits = Limits::default();
        let mut budget = WorkBudget::new(&limits);
        assert!(!json_values_equal(&json!({}), &json!([]), true, &limits, &mut budget).unwrap());
        assert!(json_values_equal(&json!({"a": 1}), &json!({"a": 1.0}), true, &limits, &mut budget).unwrap());
    }
}
