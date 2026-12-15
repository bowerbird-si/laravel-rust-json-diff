// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Configurable resource limits to protect against untrusted JSON documents and patches.

use crate::error::{Error, LimitError};
use serde_json::Value;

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

/// Default compiled size limit for [`crate::JsonValueReplace`] path filter regexes (64 KiB).
pub const DEFAULT_MAX_REGEX_SIZE: usize = 64 * 1024;

/// Resource limits enforced on untrusted JSON documents, pointers, and patches.
///
/// Use [`Limits::default`] for safe production defaults, and builder methods such as
/// [`Limits::with_max_depth`] to adjust individual bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    max_depth: usize,
    max_document_bytes: usize,
    max_nodes: usize,
    max_patch_ops: usize,
    max_pointer_segments: usize,
    max_regex_size: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_document_bytes: DEFAULT_MAX_DOCUMENT_BYTES,
            max_nodes: DEFAULT_MAX_NODES,
            max_patch_ops: DEFAULT_MAX_PATCH_OPS,
            max_pointer_segments: DEFAULT_MAX_POINTER_SEGMENTS,
            max_regex_size: DEFAULT_MAX_REGEX_SIZE,
        }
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
        }
    }

    /// Sets the maximum nesting depth.
    #[must_use]
    pub const fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Sets the maximum document byte size (both raw JSON input and estimated output size).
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

    /// Sets the compiled size limit (in bytes) for [`crate::JsonValueReplace`] path regexes.
    #[must_use]
    pub const fn with_max_regex_size(mut self, max_regex_size: usize) -> Self {
        self.max_regex_size = max_regex_size;
        self
    }

    /// Returns the maximum nesting depth.
    #[must_use]
    pub const fn max_depth(&self) -> usize {
        self.max_depth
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

    /// Returns the maximum compiled regex size in bytes.
    #[must_use]
    pub const fn max_regex_size(&self) -> usize {
        self.max_regex_size
    }

    /// Parses a JSON string while enforcing byte size, depth, and node limits.
    pub fn parse_json_str(&self, input: &str) -> Result<Value, Error> {
        self.parse_json_slice(input.as_bytes())
    }

    /// Parses JSON bytes while enforcing byte size, depth, and node limits.
    pub fn parse_json_slice(&self, input: &[u8]) -> Result<Value, Error> {
        if input.len() > self.max_document_bytes {
            return Err(LimitError::DocumentBytesExceeded {
                size: input.len(),
                limit: self.max_document_bytes,
            }
            .into());
        }
        let value: Value = serde_json::from_slice(input)?;
        self.validate_value(&value)?;
        Ok(value)
    }

    /// Validates that `value` obeys `max_depth`, `max_nodes`, and `max_document_bytes`.
    pub fn validate_value(&self, value: &Value) -> Result<ValueMetrics, LimitError> {
        measure_value(value, self)
    }
}

/// Measured structural metrics of a [`Value`] subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueMetrics {
    /// Number of JSON nodes (scalars, arrays, objects, and their descendants).
    pub nodes: usize,
    /// Conservative estimate of compact serialized JSON size in bytes.
    pub estimated_bytes: usize,
    /// Maximum nesting depth relative to the measured root (0 for a scalar or empty container).
    pub depth: usize,
}

/// Iteratively measures a [`Value`] subtree without consuming call stack, failing fast as soon as
/// any limit in `limits` is exceeded.
pub(crate) fn measure_value(value: &Value, limits: &Limits) -> Result<ValueMetrics, LimitError> {
    let mut stack: Vec<(&Value, usize)> = Vec::with_capacity(32);
    stack.push((value, 0));

    let mut nodes: usize = 0;
    let mut estimated_bytes: usize = 0;
    let mut max_seen_depth: usize = 0;

    while let Some((current, depth)) = stack.pop() {
        if depth > limits.max_depth {
            return Err(LimitError::DepthExceeded {
                limit: limits.max_depth,
            });
        }
        if depth > max_seen_depth {
            max_seen_depth = depth;
        }

        nodes = nodes.checked_add(1).ok_or(LimitError::NodesExceeded {
            nodes: usize::MAX,
            limit: limits.max_nodes,
        })?;
        if nodes > limits.max_nodes {
            return Err(LimitError::NodesExceeded {
                nodes,
                limit: limits.max_nodes,
            });
        }

        let own_bytes: usize = match current {
            Value::Null => 4,
            Value::Bool(true) => 4,
            Value::Bool(false) => 5,
            Value::Number(n) => n.to_string().len(),
            Value::String(s) => s.len().saturating_add(2),
            Value::Array(items) => {
                let commas = items.len().saturating_sub(1);
                let next_depth = depth.saturating_add(1);
                if !items.is_empty() && next_depth > limits.max_depth {
                    return Err(LimitError::DepthExceeded {
                        limit: limits.max_depth,
                    });
                }
                for item in items {
                    stack.push((item, next_depth));
                }
                2usize.saturating_add(commas)
            }
            Value::Object(map) => {
                let commas = map.len().saturating_sub(1);
                let next_depth = depth.saturating_add(1);
                if !map.is_empty() && next_depth > limits.max_depth {
                    return Err(LimitError::DepthExceeded {
                        limit: limits.max_depth,
                    });
                }
                let mut key_bytes: usize = 2usize.saturating_add(commas);
                for (k, v) in map {
                    // `"key":`
                    key_bytes = key_bytes.saturating_add(k.len().saturating_add(3));
                    stack.push((v, next_depth));
                }
                key_bytes
            }
        };

        estimated_bytes = estimated_bytes.saturating_add(own_bytes);
        if estimated_bytes > limits.max_document_bytes {
            return Err(LimitError::DocumentBytesExceeded {
                size: estimated_bytes,
                limit: limits.max_document_bytes,
            });
        }
    }

    Ok(ValueMetrics {
        nodes,
        estimated_bytes,
        depth: max_seen_depth,
    })
}

/// Checks whether inserting `added` at `target_depth` into a document with `base` metrics stays
/// within `limits`.
pub(crate) fn check_growth(
    base: ValueMetrics,
    added: ValueMetrics,
    target_depth: usize,
    limits: &Limits,
) -> Result<ValueMetrics, LimitError> {
    let projected_depth = target_depth.saturating_add(added.depth);
    if projected_depth > limits.max_depth {
        return Err(LimitError::DepthExceeded {
            limit: limits.max_depth,
        });
    }
    let projected_nodes = base.nodes.saturating_add(added.nodes);
    if projected_nodes > limits.max_nodes {
        return Err(LimitError::NodesExceeded {
            nodes: projected_nodes,
            limit: limits.max_nodes,
        });
    }
    let projected_bytes = base.estimated_bytes.saturating_add(added.estimated_bytes);
    if projected_bytes > limits.max_document_bytes {
        return Err(LimitError::DocumentBytesExceeded {
            size: projected_bytes,
            limit: limits.max_document_bytes,
        });
    }
    Ok(ValueMetrics {
        nodes: projected_nodes,
        estimated_bytes: projected_bytes,
        depth: base.depth.max(projected_depth),
    })
}
