// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 7396 JSON Merge Patch application and generation.

use crate::diff::{DiffOptions, JsonDiff};
use crate::error::{Error, LimitError};
use crate::limits::Limits;
use serde_json::{Map, Value};

/// RFC 7396 JSON Merge Patch operations.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonMergePatch`.
pub struct JsonMergePatch;

impl JsonMergePatch {
    /// Applies an RFC 7396 JSON Merge Patch to `target` in place using default [`Limits`].
    ///
    /// Mirrors `JsonMergePatch::apply(&$original, $patch)`.
    ///
    /// If an error (such as a [`LimitError`]) occurs, `target` is left unmodified.
    pub fn apply(target: &mut Value, patch: &Value) -> Result<(), Error> {
        Self::apply_with_limits(target, patch, &Limits::default())
    }

    /// Applies an RFC 7396 JSON Merge Patch to `target` in place while enforcing `limits`.
    ///
    /// If any limit is exceeded, `target` is left unmodified.
    pub fn apply_with_limits(target: &mut Value, patch: &Value, limits: &Limits) -> Result<(), Error> {
        limits.validate_value(target)?;
        limits.validate_value(patch)?;

        let mut working = target.clone();
        apply_recursive(&mut working, patch, 0, limits)?;
        limits.validate_value(&working)?;
        *target = working;
        Ok(())
    }

    /// Computes an RFC 7396 JSON Merge Patch transforming `original` into `new` using default
    /// [`Limits`].
    ///
    /// Equivalent to `(new JsonDiff($original, $new, JsonDiff::SKIP_JSON_PATCH))->getMergePatch()`.
    pub fn diff(original: &Value, new: &Value) -> Result<Value, Error> {
        Self::diff_with_limits(original, new, &Limits::default())
    }

    /// Computes an RFC 7396 JSON Merge Patch transforming `original` into `new` while enforcing
    /// `limits`.
    pub fn diff_with_limits(original: &Value, new: &Value, limits: &Limits) -> Result<Value, Error> {
        let diff = JsonDiff::with_limits::<&str>(original, new, DiffOptions::SKIP_JSON_PATCH, &[], limits)?;
        Ok(diff.merge_patch().cloned().unwrap_or(Value::Null))
    }
}

fn apply_recursive(target: &mut Value, patch: &Value, depth: usize, limits: &Limits) -> Result<(), Error> {
    if depth > limits.max_depth() {
        return Err(LimitError::DepthExceeded {
            limit: limits.max_depth(),
        }
        .into());
    }

    match patch {
        Value::Object(patch_map) => {
            if !target.is_object() {
                *target = Value::Object(Map::new());
            }
            if let Value::Object(target_map) = target {
                for (key, val) in patch_map {
                    if val.is_null() {
                        target_map.shift_remove(key);
                    } else {
                        let entry = target_map
                            .entry(key.clone())
                            .or_insert_with(|| Value::Object(Map::new()));
                        if entry.is_null() && val.is_object() {
                            *entry = Value::Object(Map::new());
                        }
                        apply_recursive(entry, val, depth + 1, limits)?;
                    }
                }
            }
            Ok(())
        }
        other => {
            *target = other.clone();
            Ok(())
        }
    }
}
