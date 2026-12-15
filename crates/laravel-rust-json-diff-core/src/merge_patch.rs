// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 7396 JSON Merge Patch application and generation.

use crate::diff::{DiffOptions, JsonDiff};
use crate::error::{Error, LimitError, bound_token};
use crate::limits::{
    Limits, ValueMetrics, WorkBudget, drop_value_iteratively, escaped_json_str_len, measure_value,
};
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
    /// Batches object deletions in linear time (avoiding quadratic `shift_remove` loops),
    /// tracks incremental node/byte budgets before cloning subtrees, and leaves `target`
    /// unmodified on any error.
    pub fn apply_with_limits(target: &mut Value, patch: &Value, limits: &Limits) -> Result<(), Error> {
        let mut metrics = limits.validate_value(target)?;
        limits.validate_value(patch)?;

        let mut budget = WorkBudget::new(limits);
        let mut working = target.clone();
        if let Err(err) = apply_recursive(&mut working, patch, 0, limits, &mut metrics, &mut budget) {
            drop_value_iteratively(working);
            return Err(err);
        }
        if let Err(err) = limits.validate_value(&working) {
            drop_value_iteratively(working);
            return Err(err.into());
        }
        let old = std::mem::replace(target, working);
        drop_value_iteratively(old);
        Ok(())
    }

    /// Computes an RFC 7396 JSON Merge Patch transforming `original` into `new` using default
    /// [`Limits`].
    ///
    /// Returns [`Error::UnrepresentableMergePatch`] if `new` introduces a brand-new object member
    /// whose value is `null`, because RFC 7396 interprets `null` object values as deletions.
    pub fn diff(original: &Value, new: &Value) -> Result<Value, Error> {
        Self::diff_with_limits(original, new, &Limits::default())
    }

    /// Computes an RFC 7396 JSON Merge Patch transforming `original` into `new` while enforcing
    /// `limits`.
    pub fn diff_with_limits(original: &Value, new: &Value, limits: &Limits) -> Result<Value, Error> {
        let diff = JsonDiff::with_limits::<&str>(original, new, DiffOptions::SKIP_JSON_PATCH, &[], limits)?;
        // Check if any added object member is literally `null`, which RFC 7396 cannot represent.
        if let Some(added_path) = find_unrepresentable_null_addition(original, new, limits)? {
            return Err(Error::UnrepresentableMergePatch {
                path: bound_token(&added_path),
            });
        }
        Ok(diff.merge_patch().cloned().unwrap_or(Value::Null))
    }
}

fn find_unrepresentable_null_addition(
    original: &Value,
    new: &Value,
    limits: &Limits,
) -> Result<Option<String>, Error> {
    let max_depth = limits.effective_max_depth();
    let mut stack: Vec<(&Value, &Value, String, usize)> = Vec::with_capacity(16);
    stack.push((original, new, String::new(), 0));

    while let Some((orig, curr, path, depth)) = stack.pop() {
        if depth > max_depth {
            return Err(LimitError::DepthExceeded { limit: max_depth }.into());
        }
        if let (Value::Object(orig_map), Value::Object(new_map)) = (orig, curr) {
            for (k, nv) in new_map {
                let child_path = format!(
                    "{}/{}",
                    path,
                    crate::pointer::JsonPointer::escape_segment(k, false)
                );
                match orig_map.get(k) {
                    None if nv.is_null() => return Ok(Some(child_path)),
                    Some(ov) if !ov.is_null() && nv.is_null() => {
                        // Setting an existing non-null key to null is also deleted by RFC 7396!
                        return Ok(Some(child_path));
                    }
                    Some(ov) if ov.is_object() && nv.is_object() => {
                        stack.push((ov, nv, child_path, depth + 1));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(None)
}

fn apply_recursive(
    target: &mut Value,
    patch: &Value,
    depth: usize,
    limits: &Limits,
    metrics: &mut ValueMetrics,
    budget: &mut WorkBudget,
) -> Result<(), Error> {
    let max_depth = limits.effective_max_depth();
    if depth > max_depth {
        return Err(LimitError::DepthExceeded { limit: max_depth }.into());
    }
    budget.charge(1)?;

    match patch {
        Value::Object(patch_map) => {
            if !target.is_object() {
                let old_m = measure_value(target, limits)?;
                let old = std::mem::replace(target, Value::Object(Map::new()));
                drop_value_iteratively(old);
                metrics.nodes = metrics.nodes.saturating_sub(old_m.nodes).saturating_add(1);
                metrics.estimated_bytes = metrics
                    .estimated_bytes
                    .saturating_sub(old_m.estimated_bytes)
                    .saturating_add(2);
            }

            if let Value::Object(target_map) = target {
                // Single linear pass for all `null` deletions (avoids O(N*M) shift_remove loop).
                let has_deletions = patch_map.values().any(Value::is_null);
                if has_deletions {
                    budget.charge(target_map.len().max(1))?;
                    let mut retained = Map::with_capacity(target_map.len());
                    for (k, v) in std::mem::take(target_map) {
                        if matches!(patch_map.get(&k), Some(Value::Null)) {
                            let rem_m = measure_value(&v, limits)?;
                            drop_value_iteratively(v);
                            metrics.nodes = metrics.nodes.saturating_sub(rem_m.nodes);
                            metrics.estimated_bytes = metrics
                                .estimated_bytes
                                .saturating_sub(rem_m.estimated_bytes)
                                .saturating_sub(escaped_json_str_len(&k).saturating_add(2));
                        } else {
                            retained.insert(k, v);
                        }
                    }
                    *target_map = retained;
                }

                for (key, val) in patch_map {
                    if val.is_null() {
                        continue;
                    }
                    budget.charge(1)?;
                    if !target_map.contains_key(key) {
                        let key_bytes = escaped_json_str_len(key).saturating_add(2);
                        let next_nodes = metrics.nodes.saturating_add(1);
                        if next_nodes > limits.max_nodes() {
                            return Err(LimitError::NodesExceeded {
                                nodes: next_nodes,
                                limit: limits.max_nodes(),
                            }
                            .into());
                        }
                        let next_bytes = metrics
                            .estimated_bytes
                            .saturating_add(key_bytes)
                            .saturating_add(2);
                        if next_bytes > limits.max_document_bytes() {
                            return Err(LimitError::DocumentBytesExceeded {
                                size: next_bytes,
                                limit: limits.max_document_bytes(),
                            }
                            .into());
                        }
                        metrics.nodes = next_nodes;
                        metrics.estimated_bytes = next_bytes;
                        target_map.insert(key.clone(), Value::Object(Map::new()));
                    }
                    if let Some(entry) = target_map.get_mut(key) {
                        if entry.is_null() && val.is_object() {
                            *entry = Value::Object(Map::new());
                        }
                        apply_recursive(entry, val, depth + 1, limits, metrics, budget)?;
                    }
                }
            }
            Ok(())
        }
        other => {
            let old_m = measure_value(target, limits)?;
            let new_m = measure_value(other, limits)?;
            if depth.saturating_add(new_m.depth) > max_depth {
                return Err(LimitError::DepthExceeded { limit: max_depth }.into());
            }
            let next_nodes = metrics
                .nodes
                .saturating_sub(old_m.nodes)
                .saturating_add(new_m.nodes);
            if next_nodes > limits.max_nodes() {
                return Err(LimitError::NodesExceeded {
                    nodes: next_nodes,
                    limit: limits.max_nodes(),
                }
                .into());
            }
            let next_bytes = metrics
                .estimated_bytes
                .saturating_sub(old_m.estimated_bytes)
                .saturating_add(new_m.estimated_bytes);
            if next_bytes > limits.max_document_bytes() {
                return Err(LimitError::DocumentBytesExceeded {
                    size: next_bytes,
                    limit: limits.max_document_bytes(),
                }
                .into());
            }
            budget.charge(new_m.nodes)?;
            let old = std::mem::replace(target, other.clone());
            drop_value_iteratively(old);
            metrics.nodes = next_nodes;
            metrics.estimated_bytes = next_bytes;
            Ok(())
        }
    }
}
