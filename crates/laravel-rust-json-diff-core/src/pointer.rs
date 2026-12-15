// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 6901 JSON Pointer parsing, formatting, and bounded value lookup/mutation.

use crate::error::{JsonPointerError, LimitError, bound_token};
use crate::limits::{
    Limits, ValueMetrics, check_delta, drop_value_iteratively, escaped_json_str_len, measure_value,
};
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
    /// When `uri_fragment` is `true`, uses RFC 3986 / RFC 6901 §6 percent-encoding (`%20` for
    /// space, preserving literal unreserved characters) with `~` encoded as `~0` and `/` as `~1`.
    #[must_use]
    pub fn escape_segment(key: &str, uri_fragment: bool) -> String {
        let escaped = escape_rfc6901_chars(key);
        if uri_fragment {
            rfc3986_fragment_encode(&escaped)
        } else {
            escaped
        }
    }

    /// Escapes a path segment using PHP `urlencode` form encoding (`+` for space) for legacy
    /// compatibility with PHP `swaggest/json-diff`.
    #[must_use]
    pub fn escape_segment_php_compat(key: &str, uri_fragment: bool) -> String {
        if uri_fragment {
            php_urlencode(key).replace("%7E", "~0").replace("%2F", "~1")
        } else {
            escape_rfc6901_chars(key)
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

    /// Splits a JSON Pointer string (JSON string `/...` or RFC 6901 §6 URI fragment `#/...`)
    /// into unescaped segments using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::splitPath($path)`. Strictly validates `~0`/`~1` escape sequences,
    /// `%XX` hex escapes, and UTF-8 in URI fragments, and preserves literal `+` per RFC 6901 §6.
    pub fn split_path(path: &str) -> Result<Vec<String>, JsonPointerError> {
        Self::split_path_with_limits(path, &Limits::default())
    }

    /// Splits a JSON Pointer string into unescaped segments while enforcing `limits`.
    pub fn split_path_with_limits(path: &str, limits: &Limits) -> Result<Vec<String>, JsonPointerError> {
        split_path_inner(path, true, limits)
    }

    /// Splits an RFC 6901 JSON string pointer (`""` or `/...`), rejecting URI fragment `#`
    /// pointers. Used by RFC 6902 [`crate::JsonPatch`] by default.
    pub fn split_json_string_path_with_limits(
        path: &str,
        limits: &Limits,
    ) -> Result<Vec<String>, JsonPointerError> {
        split_path_inner(path, false, limits)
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
        if segments.len() > limits.effective_max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: limits.effective_max_depth(),
            }
            .into());
        }

        let mut current = holder;
        for seg in segments {
            let key = seg.as_ref();
            match current {
                Value::Object(map) => {
                    current = map.get(key).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    })?;
                }
                Value::Array(arr) => {
                    let idx =
                        parse_canonical_array_index(key).ok_or_else(|| JsonPointerError::KeyNotFound {
                            key: bound_token(key),
                        })?;
                    current = arr.get(idx).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    })?;
                }
                _ => {
                    return Err(JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    });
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
    /// Mirrors `JsonPointer::add(&$holder, $pathItems, $value, $flags)` (in PHP `$flags` defaults
    /// to `JsonPointer::RECURSIVE_KEY_CREATION`).
    pub fn add<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        value: Value,
        flags: PointerFlags,
    ) -> Result<(), JsonPointerError> {
        Self::add_with_limits(holder, segments, value, flags, &Limits::default())
    }

    /// Inserts or sets `value` at `segments` in `holder` while enforcing `limits`.
    ///
    /// Validates `holder`, `value`, destination reachability, and projected aggregate metrics
    /// **before** mutating `holder` so any error leaves `holder` unmodified and rejected owned
    /// values are dropped iteratively without call-stack recursion.
    pub fn add_with_limits<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        value: Value,
        flags: PointerFlags,
        limits: &Limits,
    ) -> Result<(), JsonPointerError> {
        let base_metrics = match measure_value(holder, limits) {
            Ok(m) => m,
            Err(e) => {
                drop_value_iteratively(value);
                return Err(e.into());
            }
        };
        let _ = Self::add_with_metrics(holder, segments, value, flags, base_metrics, limits)?;
        Ok(())
    }

    /// Internal transactional `add` that reuses pre-measured `base_metrics` (avoiding full
    /// document rescans in [`crate::JsonPatch`]) and returns the updated [`ValueMetrics`].
    pub(crate) fn add_with_metrics<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        value: Value,
        flags: PointerFlags,
        base_metrics: ValueMetrics,
        limits: &Limits,
    ) -> Result<ValueMetrics, JsonPointerError> {
        if segments.len() > limits.max_pointer_segments() {
            drop_value_iteratively(value);
            return Err(LimitError::PointerSegmentsExceeded {
                count: segments.len(),
                limit: limits.max_pointer_segments(),
            }
            .into());
        }

        let val_metrics = match measure_value(&value, limits) {
            Ok(m) => m,
            Err(e) => {
                drop_value_iteratively(value);
                return Err(e.into());
            }
        };

        let preflight = match preflight_add(holder, segments, flags, limits) {
            Ok(p) => p,
            Err(e) => {
                drop_value_iteratively(value);
                return Err(e);
            }
        };

        if preflight.skip_write {
            drop_value_iteratively(value);
            return Ok(base_metrics);
        }

        let next_metrics = match preflight.project_metrics(base_metrics, val_metrics, segments.len(), limits)
        {
            Ok(m) => m,
            Err(e) => {
                drop_value_iteratively(value);
                return Err(e.into());
            }
        };

        // Preflight succeeded: perform the mutation (depth already bounded by effective_max_depth).
        add_mut_checked(holder, segments, value, flags)?;
        Ok(next_metrics)
    }

    /// Restores a previously removed value back to its exact `segments` location in `holder`.
    /// Used to guarantee single-operation atomicity when a `move` fails after removing `from`.
    pub(crate) fn restore_removed_at<S: AsRef<str>>(holder: &mut Value, segments: &[S], value: Value) {
        let Some((leaf, parents)) = segments.split_last() else {
            let old = std::mem::replace(holder, value);
            drop_value_iteratively(old);
            return;
        };
        let mut cur = holder;
        for seg in parents {
            let key = seg.as_ref();
            match cur {
                Value::Object(map) => {
                    let Some(next) = map.get_mut(key) else {
                        drop_value_iteratively(value);
                        return;
                    };
                    cur = next;
                }
                Value::Array(arr) => {
                    let Some(idx) = parse_canonical_array_index(key) else {
                        drop_value_iteratively(value);
                        return;
                    };
                    let Some(next) = arr.get_mut(idx) else {
                        drop_value_iteratively(value);
                        return;
                    };
                    cur = next;
                }
                _ => {
                    drop_value_iteratively(value);
                    return;
                }
            }
        }
        let leaf_key = leaf.as_ref();
        match cur {
            Value::Object(map) => {
                map.insert(leaf_key.to_owned(), value);
            }
            Value::Array(arr) => {
                if let Some(idx) = parse_canonical_array_index(leaf_key) {
                    let pos = idx.min(arr.len());
                    arr.insert(pos, value);
                } else {
                    drop_value_iteratively(value);
                }
            }
            _ => {
                drop_value_iteratively(value);
            }
        }
    }

    /// Removes and returns the value at `segments` in `holder` using default [`Limits`].
    ///
    /// Mirrors `JsonPointer::remove(&$holder, $pathItems, $flags)`.
    /// Rejects removing the root document (`segments.is_empty()`) with
    /// [`JsonPointerError::CannotRemoveRoot`].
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
        flags: PointerFlags,
        limits: &Limits,
    ) -> Result<Value, JsonPointerError> {
        measure_value(holder, limits)?;
        Self::remove_unchecked_holder(holder, segments, flags, limits).map(|(val, _)| val)
    }

    /// Internal `remove` for callers that already validated `holder` against `limits`.
    /// Returns `(removed_value, removed_overhead_bytes_and_shift_cost)`.
    pub(crate) fn remove_unchecked_holder<S: AsRef<str>>(
        holder: &mut Value,
        segments: &[S],
        _flags: PointerFlags,
        limits: &Limits,
    ) -> Result<(Value, RemoveCost), JsonPointerError> {
        if segments.len() > limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: segments.len(),
                limit: limits.max_pointer_segments(),
            }
            .into());
        }
        if segments.len() > limits.effective_max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: limits.effective_max_depth(),
            }
            .into());
        }
        if segments.is_empty() {
            return Err(JsonPointerError::CannotRemoveRoot);
        }

        let mut current = holder;
        let last_idx = segments.len() - 1;

        for seg in &segments[..last_idx] {
            let key = seg.as_ref();
            match current {
                Value::Object(map) => {
                    current = map.get_mut(key).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    })?;
                }
                Value::Array(arr) => {
                    let idx =
                        parse_canonical_array_index(key).ok_or_else(|| JsonPointerError::KeyNotFound {
                            key: bound_token(key),
                        })?;
                    current = arr.get_mut(idx).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    })?;
                }
                _ => {
                    return Err(JsonPointerError::KeyNotFound {
                        key: bound_token(key),
                    });
                }
            }
        }

        let leaf_key = segments[last_idx].as_ref();
        match current {
            Value::Object(map) => {
                let had_multiple = map.len() > 1;
                let removed = map
                    .shift_remove(leaf_key)
                    .ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(leaf_key),
                    })?;
                let overhead = escaped_json_str_len(leaf_key)
                    .saturating_add(1)
                    .saturating_add(usize::from(had_multiple));
                Ok((
                    removed,
                    RemoveCost {
                        overhead_bytes: overhead,
                    },
                ))
            }
            Value::Array(arr) => {
                let idx =
                    parse_canonical_array_index(leaf_key).ok_or_else(|| JsonPointerError::KeyNotFound {
                        key: bound_token(leaf_key),
                    })?;
                if idx >= arr.len() {
                    return Err(JsonPointerError::KeyNotFound {
                        key: bound_token(leaf_key),
                    });
                }
                let had_multiple = arr.len() > 1;
                let removed = arr.remove(idx);
                Ok((
                    removed,
                    RemoveCost {
                        overhead_bytes: usize::from(had_multiple),
                    },
                ))
            }
            _ => Err(JsonPointerError::KeyNotFound {
                key: bound_token(leaf_key),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RemoveCost {
    pub(crate) overhead_bytes: usize,
}

pub(crate) struct AddPreflight {
    pub(crate) skip_write: bool,
    pub(crate) replaced_metrics: Option<ValueMetrics>,
    pub(crate) created_nodes: usize,
    pub(crate) created_bytes: usize,
    pub(crate) extra_bytes: usize,
}

impl AddPreflight {
    pub(crate) fn project_metrics(
        &self,
        base_metrics: ValueMetrics,
        val_metrics: ValueMetrics,
        target_depth: usize,
        limits: &Limits,
    ) -> Result<ValueMetrics, LimitError> {
        let added_total = ValueMetrics {
            nodes: val_metrics.nodes.saturating_add(self.created_nodes),
            estimated_bytes: val_metrics.estimated_bytes.saturating_add(self.created_bytes),
            depth: val_metrics.depth,
        };
        check_delta(
            base_metrics,
            self.replaced_metrics,
            added_total,
            self.extra_bytes,
            target_depth,
            limits,
        )
    }
}

/// Validates target reachability, flag rules, and exact byte/node deltas BEFORE mutating `holder`.
pub(crate) fn preflight_add<S: AsRef<str>>(
    holder: &Value,
    segments: &[S],
    flags: PointerFlags,
    limits: &Limits,
) -> Result<AddPreflight, JsonPointerError> {
    let recursive = flags.contains(PointerFlags::RECURSIVE_KEY_CREATION);
    let strict = flags.contains(PointerFlags::STRICT_MODE);
    let skip_if_isset = flags.contains(PointerFlags::SKIP_IF_ISSET);

    if segments.is_empty() {
        if skip_if_isset && !holder.is_null() {
            return Ok(AddPreflight {
                skip_write: true,
                replaced_metrics: None,
                created_nodes: 0,
                created_bytes: 0,
                extra_bytes: 0,
            });
        }
        let replaced = measure_value(holder, limits)?;
        return Ok(AddPreflight {
            skip_write: false,
            replaced_metrics: Some(replaced),
            created_nodes: 0,
            created_bytes: 0,
            extra_bytes: 0,
        });
    }

    let mut current: Option<&Value> = Some(holder);
    let mut replaced_metrics: Option<ValueMetrics> = None;
    let mut created_nodes: usize = 0;
    let mut created_bytes: usize = 0;
    let mut extra_bytes: usize = 0;
    let last_idx = segments.len() - 1;

    for (depth, seg) in segments.iter().enumerate() {
        let key = seg.as_ref();
        let is_last = depth == last_idx;

        match current {
            Some(Value::Object(map)) => {
                if is_last {
                    if let Some(existing) = map.get(key) {
                        if skip_if_isset && !existing.is_null() {
                            return Ok(AddPreflight {
                                skip_write: true,
                                replaced_metrics: None,
                                created_nodes: 0,
                                created_bytes: 0,
                                extra_bytes: 0,
                            });
                        }
                        let replaced = measure_value(existing, limits)?;
                        return Ok(AddPreflight {
                            skip_write: false,
                            replaced_metrics: Some(replaced),
                            created_nodes,
                            created_bytes,
                            extra_bytes,
                        });
                    }
                    // New object key: `,` (if non-empty) + `"key":`
                    let key_overhead = usize::from(!map.is_empty())
                        .saturating_add(escaped_json_str_len(key))
                        .saturating_add(1);
                    extra_bytes = extra_bytes.saturating_add(key_overhead);
                    return Ok(AddPreflight {
                        skip_write: false,
                        replaced_metrics,
                        created_nodes,
                        created_bytes,
                        extra_bytes,
                    });
                }

                match map.get(key) {
                    Some(Value::Null) if !recursive => {
                        return Err(JsonPointerError::NonExistentPathItem {
                            key: bound_token(key),
                        });
                    }
                    Some(next) => {
                        current = Some(next);
                    }
                    None if recursive => {
                        let key_overhead = usize::from(!map.is_empty())
                            .saturating_add(escaped_json_str_len(key))
                            .saturating_add(1);
                        extra_bytes = extra_bytes.saturating_add(key_overhead);
                        // Missing ancestor container will be created on the next step.
                        created_nodes = created_nodes.saturating_add(1);
                        created_bytes = created_bytes.saturating_add(2);
                        current = None;
                    }
                    None => {
                        return Err(JsonPointerError::NonExistentPathItem {
                            key: bound_token(key),
                        });
                    }
                }
            }
            Some(Value::Null) | None => {
                if !recursive {
                    return Err(JsonPointerError::NonExistentPathItem {
                        key: bound_token(key),
                    });
                }
                if current.is_some() {
                    // Converting an existing `null` (1 node, 4 bytes) into `{}` or `[]` (1 node, 2 bytes).
                    replaced_metrics = Some(ValueMetrics {
                        nodes: 1,
                        estimated_bytes: 4,
                        depth: 0,
                    });
                    created_nodes = created_nodes.saturating_add(1);
                    created_bytes = created_bytes.saturating_add(2);
                }
                if key == "0" {
                    if is_last {
                        return Ok(AddPreflight {
                            skip_write: false,
                            replaced_metrics,
                            created_nodes,
                            created_bytes,
                            extra_bytes,
                        });
                    }
                    created_nodes = created_nodes.saturating_add(1);
                    created_bytes = created_bytes.saturating_add(2);
                    current = None;
                } else {
                    extra_bytes = extra_bytes
                        .saturating_add(escaped_json_str_len(key))
                        .saturating_add(1);
                    if is_last {
                        return Ok(AddPreflight {
                            skip_write: false,
                            replaced_metrics,
                            created_nodes,
                            created_bytes,
                            extra_bytes,
                        });
                    }
                    created_nodes = created_nodes.saturating_add(1);
                    created_bytes = created_bytes.saturating_add(2);
                    current = None;
                }
            }
            Some(Value::Array(arr)) => {
                // Only coerce empty array `[]` to `{}` when NOT strict and `key` is a genuine
                // non-numeric member name (never signed, leading-zero, or overflowing integers).
                if arr.is_empty() && !strict && key != "-" && !looks_like_numeric_index(key) {
                    extra_bytes = extra_bytes
                        .saturating_add(escaped_json_str_len(key))
                        .saturating_add(1);
                    if is_last {
                        return Ok(AddPreflight {
                            skip_write: false,
                            replaced_metrics,
                            created_nodes,
                            created_bytes,
                            extra_bytes,
                        });
                    }
                    if !recursive {
                        return Err(JsonPointerError::NonExistentPathItem {
                            key: bound_token(key),
                        });
                    }
                    created_nodes = created_nodes.saturating_add(1);
                    created_bytes = created_bytes.saturating_add(2);
                    current = None;
                    continue;
                }

                if key == "-" {
                    if !is_last {
                        return Err(JsonPointerError::NonTerminalAppend);
                    }
                    extra_bytes = extra_bytes.saturating_add(usize::from(!arr.is_empty()));
                    return Ok(AddPreflight {
                        skip_write: false,
                        replaced_metrics,
                        created_nodes,
                        created_bytes,
                        extra_bytes,
                    });
                }

                let idx = parse_array_index_checked(key)?;

                if idx > arr.len() {
                    if recursive {
                        // Sparse array-to-object conversion adds `"i":` for each existing element + new key.
                        for i in 0..arr.len() {
                            extra_bytes = extra_bytes.saturating_add(i.to_string().len()).saturating_add(3);
                        }
                        extra_bytes = extra_bytes
                            .saturating_add(usize::from(!arr.is_empty()))
                            .saturating_add(escaped_json_str_len(key))
                            .saturating_add(1);
                        if is_last {
                            return Ok(AddPreflight {
                                skip_write: false,
                                replaced_metrics,
                                created_nodes,
                                created_bytes,
                                extra_bytes,
                            });
                        }
                        created_nodes = created_nodes.saturating_add(1);
                        created_bytes = created_bytes.saturating_add(2);
                        current = None;
                        continue;
                    }
                    return Err(JsonPointerError::IndexOutOfBounds {
                        index: idx,
                        len: arr.len(),
                    });
                }

                if is_last {
                    // Array insertion always splices at `idx` (matching PHP `array_splice`), even
                    // when `SKIP_IF_ISSET` is set.
                    extra_bytes = extra_bytes.saturating_add(usize::from(!arr.is_empty()));
                    return Ok(AddPreflight {
                        skip_write: false,
                        replaced_metrics,
                        created_nodes,
                        created_bytes,
                        extra_bytes,
                    });
                }

                if idx == arr.len() {
                    if recursive {
                        extra_bytes = extra_bytes.saturating_add(usize::from(!arr.is_empty()));
                        created_nodes = created_nodes.saturating_add(1);
                        created_bytes = created_bytes.saturating_add(2);
                        current = None;
                        continue;
                    }
                    return Err(JsonPointerError::NonExistentPathItem {
                        key: bound_token(key),
                    });
                }

                current = Some(&arr[idx]);
            }
            Some(_) => {
                if is_last {
                    return Err(JsonPointerError::InvalidArrayIndex {
                        key: bound_token(key),
                    });
                }
                return Err(JsonPointerError::NonExistentPathItem {
                    key: bound_token(key),
                });
            }
        }
    }

    Ok(AddPreflight {
        skip_write: false,
        replaced_metrics: None,
        created_nodes,
        created_bytes,
        extra_bytes,
    })
}

pub(crate) fn add_mut_checked<S: AsRef<str>>(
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
            drop_value_iteratively(value);
            return Ok(());
        }
        let old = std::mem::replace(current, value);
        drop_value_iteratively(old);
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
                    drop_value_iteratively(value);
                    return Ok(());
                }
                if let Some(old) = map.insert(key.to_owned(), value) {
                    drop_value_iteratively(old);
                }
                return Ok(());
            }

            if !map.contains_key(key) {
                if recursive {
                    map.insert(key.to_owned(), Value::Null);
                } else {
                    drop_value_iteratively(value);
                    return Err(JsonPointerError::NonExistentPathItem {
                        key: bound_token(key),
                    });
                }
            }

            let next = map
                .get_mut(key)
                .ok_or_else(|| JsonPointerError::NonExistentPathItem {
                    key: bound_token(key),
                })?;
            add_mut_checked(next, rest, value, flags)
        }
        Value::Null => {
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
                    add_mut_checked(&mut a[0], rest, value, flags)?;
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
                    add_mut_checked(next, rest, value, flags)?;
                }
                Ok(())
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() && !strict && key != "-" && !looks_like_numeric_index(key) {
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
                    add_mut_checked(next, rest, value, flags)?;
                }
                return Ok(());
            }

            if key == "-" {
                arr.push(value);
                return Ok(());
            }

            let idx = parse_array_index_checked(key)?;

            if idx > arr.len() && recursive {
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
                    add_mut_checked(next, rest, value, flags)?;
                }
                return Ok(());
            }

            if is_last {
                if idx < arr.len() {
                    arr.insert(idx, value);
                } else {
                    arr.push(value);
                }
                return Ok(());
            }

            if idx == arr.len() && recursive {
                arr.push(Value::Null);
            }

            add_mut_checked(&mut arr[idx], rest, value, flags)
        }
        _ => {
            drop_value_iteratively(value);
            Err(JsonPointerError::InvalidArrayIndex {
                key: bound_token(key),
            })
        }
    }
}

fn split_path_inner(
    path: &str,
    allow_uri_fragment: bool,
    limits: &Limits,
) -> Result<Vec<String>, JsonPointerError> {
    if path.len() > limits.max_document_bytes() {
        return Err(LimitError::DocumentBytesExceeded {
            size: path.len(),
            limit: limits.max_document_bytes(),
        }
        .into());
    }

    if path.is_empty() {
        return Ok(Vec::new());
    }

    let decoded_storage: String;
    let body: &str = if let Some(rest) = path.strip_prefix('#') {
        if !allow_uri_fragment {
            return Err(JsonPointerError::InvalidPrefix {
                path: bound_token(path),
            });
        }
        // RFC 6901 §6: percent-decode the fragment once before splitting on `/`,
        // preserving literal `+` and validating `%XX` hex digits and UTF-8.
        decoded_storage = rfc3986_percent_decode(rest)?;
        if decoded_storage.is_empty() {
            return Ok(Vec::new());
        }
        let Some(after_slash) = decoded_storage.strip_prefix('/') else {
            return Err(JsonPointerError::InvalidPrefix {
                path: bound_token(path),
            });
        };
        after_slash
    } else if let Some(after_slash) = path.strip_prefix('/') {
        after_slash
    } else {
        return Err(JsonPointerError::InvalidPrefix {
            path: bound_token(path),
        });
    };

    let mut segments = Vec::new();
    for raw in body.split('/') {
        let next_count = segments.len().saturating_add(1);
        if next_count > limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: next_count,
                limit: limits.max_pointer_segments(),
            }
            .into());
        }
        segments.push(unescape_segment_strict(raw)?);
    }

    Ok(segments)
}

fn escape_rfc6901_chars(key: &str) -> String {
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

/// Strictly unescapes `~1` -> `/` and `~0` -> `~` per RFC 6901 §3–4, rejecting any `~` not
/// followed by `0` or `1`.
fn unescape_segment_strict(segment: &str) -> Result<String, JsonPointerError> {
    if !segment.contains('~') {
        return Ok(segment.to_owned());
    }
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'~' {
            if i + 1 >= bytes.len() {
                return Err(JsonPointerError::InvalidEscape {
                    segment: bound_token(segment),
                });
            }
            match bytes[i + 1] {
                b'0' => out.push(b'~'),
                b'1' => out.push(b'/'),
                _ => {
                    return Err(JsonPointerError::InvalidEscape {
                        segment: bound_token(segment),
                    });
                }
            }
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| JsonPointerError::InvalidUtf8 {
        segment: bound_token(segment),
    })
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

/// Returns `true` if `seg` looks like an array index attempt (digits, leading zeros, signed
/// integers, or scientific notation like `1e0`) so empty-array coercion never hides invalid
/// numeric array indices.
fn looks_like_numeric_index(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let rest = if matches!(bytes[0], b'+' | b'-') {
        &bytes[1..]
    } else {
        bytes
    };
    if rest.is_empty() {
        return false;
    }
    if rest.iter().all(u8::is_ascii_digit) {
        return true;
    }
    // Reject `1e0` / `1E0` numeric forms on empty arrays as well.
    if let Some(pos) = rest.iter().position(|&b| b == b'e' || b == b'E') {
        let mantissa = &rest[..pos];
        let exp = &rest[pos + 1..];
        let exp_digits = if exp.first().is_some_and(|&b| b == b'+' || b == b'-') {
            &exp[1..]
        } else {
            exp
        };
        return !mantissa.is_empty()
            && mantissa.iter().all(u8::is_ascii_digit)
            && !exp_digits.is_empty()
            && exp_digits.iter().all(u8::is_ascii_digit);
    }
    false
}

/// Parses an array index, distinguishing negative integers from other invalid segments.
pub(crate) fn parse_array_index_checked(seg: &str) -> Result<usize, JsonPointerError> {
    if let Some(rest) = seg.strip_prefix('-')
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(JsonPointerError::NegativeIndex {
            key: bound_token(seg),
        });
    }
    parse_canonical_array_index(seg).ok_or_else(|| JsonPointerError::InvalidArrayIndex {
        key: bound_token(seg),
    })
}

/// RFC 3986 / RFC 6901 §6 percent-encoding for URI fragment identifier representation.
/// Leaves RFC 3986 unreserved characters (`A-Za-z0-9-._~`) literal and encodes everything else
/// (including space as `%20`, `%` as `%25`, `{` as `%7B`, etc.) in uppercase `%XX`.
fn rfc3986_fragment_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(b));
            }
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 0x0F)]));
            }
        }
    }
    out
}

/// Strictly percent-decodes an RFC 3986 URI fragment (`%XX` -> byte), preserving literal `+`
/// and rejecting malformed `%` escapes or invalid UTF-8.
fn rfc3986_percent_decode(input: &str) -> Result<String, JsonPointerError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(JsonPointerError::InvalidPercentEncoding {
                    segment: bound_token(input),
                });
            }
            let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) else {
                return Err(JsonPointerError::InvalidPercentEncoding {
                    segment: bound_token(input),
                });
            };
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| JsonPointerError::InvalidUtf8 {
        segment: bound_token(input),
    })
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

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
