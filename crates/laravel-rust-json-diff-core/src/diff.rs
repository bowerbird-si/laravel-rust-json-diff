// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Unordered JSON diffing, key-order rearrangement, array rearrangement, and bounded patch
//! generation.

use crate::error::{Error, LimitError};
use crate::hash::JsonHash;
use crate::limits::{
    Limits, ValueMetrics, WorkBudget, clone_value_iteratively, escaped_json_str_len, measure_value,
};
use crate::merge_patch::find_unrepresentable_null_member;
use crate::patch::{JsonPatch, PatchFlags, PatchOp};
use crate::pointer::{JsonPointer, PointerFlags, add_mut_checked, preflight_add};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::{BitOr, BitOrAssign};

/// Option bitflags for [`JsonDiff`].
///
/// Mirrors the `JsonDiff::*` constants in `swaggest/json-diff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DiffOptions(u32);

impl DiffOptions {
    /// No options set.
    pub const NONE: Self = Self(0);

    /// Rearrange array items to minimize differences (`JsonDiff::REARRANGE_ARRAYS`).
    pub const REARRANGE_ARRAYS: Self = Self(1);

    /// Stop comparison as soon as the first difference is found (`JsonDiff::STOP_ON_DIFF`).
    pub const STOP_ON_DIFF: Self = Self(2);

    /// Format JSON Pointers using URI Fragment Identifier Representation (`#/c%25d`) instead of
    /// JSON String Representation (`/c%d`) (`JsonDiff::JSON_URI_FRAGMENT_ID`).
    pub const JSON_URI_FRAGMENT_ID: Self = Self(4);

    /// Do not build an RFC 6902 [`JsonPatch`] (`JsonDiff::SKIP_JSON_PATCH`).
    pub const SKIP_JSON_PATCH: Self = Self(8);

    /// Do not build an RFC 7396 JSON Merge Patch (`JsonDiff::SKIP_JSON_MERGE_PATCH`).
    pub const SKIP_JSON_MERGE_PATCH: Self = Self(16);

    /// Accepted for API familiarity with PHP `JsonDiff::TOLERATE_ASSOCIATIVE_ARRAYS`.
    ///
    /// Rust's `serde_json::Value` distinguishes objects from arrays at the type level, so this
    /// flag has no runtime effect.
    pub const TOLERATE_ASSOCIATIVE_ARRAYS: Self = Self(32);

    /// Collect [`ModifiedPathDiff`] entries for [`JsonDiff::modified_diff`]
    /// (`JsonDiff::COLLECT_MODIFIED_DIFF`).
    pub const COLLECT_MODIFIED_DIFF: Self = Self(64);

    /// Omit RFC 6902 `test` operations before `replace` operations in the generated [`JsonPatch`]
    /// (`JsonDiff::SKIP_TEST_OPS`).
    pub const SKIP_TEST_OPS: Self = Self(128);

    /// Returns `true` if all bits in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Combines two option sets.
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

impl BitOr for DiffOptions {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOrAssign for DiffOptions {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// A single modified leaf path with its original and new values.
///
/// Mirrors PHP `Swaggest\JsonDiff\ModifiedPathDiff`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModifiedPathDiff {
    /// JSON Pointer path of the modified value.
    pub path: String,
    /// Value in the original document.
    pub original: Value,
    /// Value in the new document.
    pub new: Value,
}

/// Result of comparing two JSON documents.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonDiff`.
#[derive(Debug, Clone)]
pub struct JsonDiff {
    options: DiffOptions,
    skip_paths: HashSet<String>,
    limits: Limits,

    merge: Option<Value>,
    unrepresentable_merge_path: Option<String>,

    added: Option<Value>,
    added_metrics: ValueMetrics,
    added_cnt: usize,
    added_paths: Vec<String>,

    removed: Option<Value>,
    removed_metrics: ValueMetrics,
    removed_cnt: usize,
    removed_paths: Vec<String>,

    modified_original: Option<Value>,
    modified_orig_metrics: ValueMetrics,
    modified_new: Option<Value>,
    modified_new_metrics: ValueMetrics,
    modified_cnt: usize,
    modified_paths: Vec<String>,
    modified_diff: Vec<ModifiedPathDiff>,

    rearranged: Value,
    json_patch: Option<JsonPatch>,
    json_hash: Option<JsonHash>,

    // Per-diff resource accounting (not part of external equality).
    retained_bytes: usize,
    budget: WorkBudget,
}

impl JsonDiff {
    /// Compares `original` and `new` with `options` and default [`Limits`].
    ///
    /// Mirrors `new JsonDiff($original, $new, $options)`.
    pub fn new(original: &Value, new: &Value, options: DiffOptions) -> Result<Self, Error> {
        Self::with_limits::<&str>(original, new, options, &[], &Limits::default())
    }

    /// Compares `original` and `new` with `options`, `skip_paths`, and default [`Limits`].
    ///
    /// Mirrors `new JsonDiff($original, $new, $options, $skipPaths)`.
    pub fn with_skip_paths<S: AsRef<str>>(
        original: &Value,
        new: &Value,
        options: DiffOptions,
        skip_paths: &[S],
    ) -> Result<Self, Error> {
        Self::with_limits(original, new, options, skip_paths, &Limits::default())
    }

    /// Compares `original` and `new` while enforcing custom [`Limits`].
    pub fn with_limits<S: AsRef<str>>(
        original: &Value,
        new: &Value,
        options: DiffOptions,
        skip_paths: &[S],
        limits: &Limits,
    ) -> Result<Self, Error> {
        limits.validate_value(original)?;
        let new_metrics = limits.validate_value(new)?;

        // Bound skip_paths before copying into HashSet.
        let mut skip_bytes: usize = 0;
        let mut skip_set = HashSet::with_capacity(skip_paths.len().min(1024));
        for s in skip_paths {
            let text = s.as_ref();
            skip_bytes = skip_bytes.saturating_add(text.len().saturating_add(16));
            if skip_bytes > limits.max_document_bytes() {
                return Err(LimitError::DocumentBytesExceeded {
                    size: skip_bytes,
                    limit: limits.max_document_bytes(),
                }
                .into());
            }
            skip_set.insert(text.to_owned());
        }

        // Account for the retained `rearranged` output copy up front.
        let initial_retained = skip_bytes.saturating_add(new_metrics.estimated_bytes);
        if initial_retained > limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: initial_retained,
                limit: limits.max_document_bytes(),
            }
            .into());
        }

        let json_patch = if options.contains(DiffOptions::SKIP_JSON_PATCH) {
            None
        } else {
            let mut p = JsonPatch::new();
            if options.contains(DiffOptions::JSON_URI_FRAGMENT_ID) {
                p.set_flags(PatchFlags::ALLOW_URI_FRAGMENT_POINTERS);
            }
            Some(p)
        };

        let empty_tree = ValueMetrics {
            nodes: 1,
            estimated_bytes: 4,
            depth: 0,
        };

        let mut diff = Self {
            options,
            skip_paths: skip_set,
            limits: *limits,
            merge: None,
            unrepresentable_merge_path: None,
            added: None,
            added_metrics: empty_tree,
            added_cnt: 0,
            added_paths: Vec::new(),
            removed: None,
            removed_metrics: empty_tree,
            removed_cnt: 0,
            removed_paths: Vec::new(),
            modified_original: None,
            modified_orig_metrics: empty_tree,
            modified_new: None,
            modified_new_metrics: empty_tree,
            modified_cnt: 0,
            modified_paths: Vec::new(),
            modified_diff: Vec::new(),
            rearranged: Value::Null,
            json_patch,
            json_hash: None,
            retained_bytes: initial_retained,
            budget: WorkBudget::new(limits),
        };

        let mut path = if options.contains(DiffOptions::JSON_URI_FRAGMENT_ID) {
            String::from("#")
        } else {
            String::new()
        };
        let mut path_items: Vec<String> = Vec::new();

        let (rearranged, maybe_merge) = diff.process(original, new, &mut path, &mut path_items, 0)?;
        diff.rearranged = rearranged;

        if !options.contains(DiffOptions::SKIP_JSON_MERGE_PATCH)
            && !options.contains(DiffOptions::STOP_ON_DIFF)
        {
            if let Some(unrep_path) =
                find_unrepresentable_null_member(Some(original), &diff.rearranged, limits, &mut diff.budget)?
            {
                diff.merge = None;
                diff.unrepresentable_merge_path = Some(unrep_path);
            } else {
                diff.merge = Some(match maybe_merge {
                    Some(m) => m,
                    None => {
                        // Unchanged document: objects produce `{}` (RFC 7396 no-op), while arrays and
                        // scalars return themselves so applying the merge patch preserves the target.
                        if new.is_object() {
                            diff.charge_retained(2)?;
                            Value::Object(Map::new())
                        } else {
                            diff.charge_retained(new_metrics.estimated_bytes)?;
                            clone_value_iteratively(new)
                        }
                    }
                });
            }
        }

        Ok(diff)
    }

    /// Returns the total number of differences (`added + modified + removed`).
    ///
    /// Mirrors `JsonDiff::getDiffCnt()`.
    #[must_use]
    pub const fn diff_cnt(&self) -> usize {
        self.added_cnt + self.modified_cnt + self.removed_cnt
    }

    /// Returns removals as a partial JSON value from `original`, or `None` if nothing was removed.
    ///
    /// Mirrors `JsonDiff::getRemoved()`.
    #[must_use]
    pub const fn removed(&self) -> Option<&Value> {
        self.removed.as_ref()
    }

    /// Returns the list of JSON Pointer paths removed from `original`.
    ///
    /// Mirrors `JsonDiff::getRemovedPaths()`.
    #[must_use]
    pub fn removed_paths(&self) -> &[String] {
        &self.removed_paths
    }

    /// Returns the number of removals.
    ///
    /// Mirrors `JsonDiff::getRemovedCnt()`.
    #[must_use]
    pub const fn removed_cnt(&self) -> usize {
        self.removed_cnt
    }

    /// Returns additions as a partial JSON value from `new`, or `None` if nothing was added.
    ///
    /// Mirrors `JsonDiff::getAdded()`.
    #[must_use]
    pub const fn added(&self) -> Option<&Value> {
        self.added.as_ref()
    }

    /// Returns the number of additions.
    ///
    /// Mirrors `JsonDiff::getAddedCnt()`.
    #[must_use]
    pub const fn added_cnt(&self) -> usize {
        self.added_cnt
    }

    /// Returns the list of JSON Pointer paths added in `new`.
    ///
    /// Mirrors `JsonDiff::getAddedPaths()`.
    #[must_use]
    pub fn added_paths(&self) -> &[String] {
        &self.added_paths
    }

    /// Returns modifications as a partial JSON value from `original`, or `None`.
    ///
    /// Mirrors `JsonDiff::getModifiedOriginal()`.
    #[must_use]
    pub const fn modified_original(&self) -> Option<&Value> {
        self.modified_original.as_ref()
    }

    /// Returns modifications as a partial JSON value from `new`, or `None`.
    ///
    /// Mirrors `JsonDiff::getModifiedNew()`.
    #[must_use]
    pub const fn modified_new(&self) -> Option<&Value> {
        self.modified_new.as_ref()
    }

    /// Returns the number of modifications.
    ///
    /// Mirrors `JsonDiff::getModifiedCnt()`.
    #[must_use]
    pub const fn modified_cnt(&self) -> usize {
        self.modified_cnt
    }

    /// Returns the list of JSON Pointer paths modified from `original` to `new`.
    ///
    /// Mirrors `JsonDiff::getModifiedPaths()`.
    #[must_use]
    pub fn modified_paths(&self) -> &[String] {
        &self.modified_paths
    }

    /// Returns the list of [`ModifiedPathDiff`] entries when [`DiffOptions::COLLECT_MODIFIED_DIFF`]
    /// was enabled.
    ///
    /// Mirrors `JsonDiff::getModifiedDiff()`.
    #[must_use]
    pub fn modified_diff(&self) -> &[ModifiedPathDiff] {
        &self.modified_diff
    }

    /// Returns `new` rearranged to preserve `original`'s key order (and array order when
    /// [`DiffOptions::REARRANGE_ARRAYS`] is enabled).
    ///
    /// Mirrors `JsonDiff::getRearranged()`.
    #[must_use]
    pub const fn rearranged(&self) -> &Value {
        &self.rearranged
    }

    /// Returns the generated RFC 6902 [`JsonPatch`], or `None` when
    /// [`DiffOptions::SKIP_JSON_PATCH`] was set.
    ///
    /// Mirrors `JsonDiff::getPatch()`.
    #[must_use]
    pub const fn patch(&self) -> Option<&JsonPatch> {
        self.json_patch.as_ref()
    }

    /// Returns the generated RFC 7396 JSON Merge Patch value, or `None` when
    /// [`DiffOptions::SKIP_JSON_MERGE_PATCH`] or [`DiffOptions::STOP_ON_DIFF`] was set, or when
    /// the diff introduces or updates an object member to `null` (which RFC 7396 cannot represent
    /// without deleting the member; inspect [`Self::unrepresentable_merge_path`]).
    ///
    /// Mirrors `JsonDiff::getMergePatch()`.
    #[must_use]
    pub const fn merge_patch(&self) -> Option<&Value> {
        self.merge.as_ref()
    }

    /// Returns the first JSON Pointer path where an object member was added or set to `null`,
    /// making the diff unrepresentable as an RFC 7396 JSON Merge Patch (in which case
    /// [`Self::merge_patch`] returns `None`).
    #[must_use]
    pub fn unrepresentable_merge_path(&self) -> Option<&str> {
        self.unrepresentable_merge_path.as_deref()
    }

    fn charge_retained(&mut self, bytes: usize) -> Result<(), Error> {
        let next = self.retained_bytes.saturating_add(bytes);
        if next > self.limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: next,
                limit: self.limits.max_document_bytes(),
            }
            .into());
        }
        self.retained_bytes = next;
        Ok(())
    }

    fn push_patch_op(&mut self, op: PatchOp, extra_bytes: usize) -> Result<(), Error> {
        if let Some(patch) = &mut self.json_patch {
            let next_len = patch.len().saturating_add(1);
            if next_len > self.limits.max_patch_ops() {
                return Err(LimitError::PatchOpsExceeded {
                    count: next_len,
                    limit: self.limits.max_patch_ops(),
                }
                .into());
            }
            let op_bytes = op.path().len().saturating_add(extra_bytes).saturating_add(16);
            self.charge_retained(op_bytes)?;
            if let Some(patch_mut) = &mut self.json_patch {
                patch_mut.op(op);
            }
        }
        Ok(())
    }

    /// Incrementally adds `value` into one of the partial diff trees (`added`, `removed`,
    /// `modified_original`, `modified_new`) using its running [`ValueMetrics`] instead of
    /// remeasuring the full accumulated tree on every insertion.
    fn add_to_opt(
        &mut self,
        target: &mut Option<Value>,
        metrics: &mut ValueMetrics,
        path_items: &[String],
        value: &Value,
        val_metrics: ValueMetrics,
    ) -> Result<(), Error> {
        if path_items.len() > self.limits.max_pointer_segments() {
            return Err(LimitError::PointerSegmentsExceeded {
                count: path_items.len(),
                limit: self.limits.max_pointer_segments(),
            }
            .into());
        }
        self.budget
            .charge(val_metrics.nodes.saturating_add(path_items.len()))?;

        let is_new_tree = target.is_none();
        let holder = target.get_or_insert(Value::Null);
        let preflight = preflight_add(
            holder,
            path_items,
            PointerFlags::RECURSIVE_KEY_CREATION,
            &self.limits,
        )?;
        if preflight.skip_write {
            return Ok(());
        }
        let next_metrics =
            preflight.project_metrics(*metrics, val_metrics, path_items.len(), &self.limits)?;
        let delta_bytes = if is_new_tree {
            next_metrics.estimated_bytes
        } else {
            next_metrics
                .estimated_bytes
                .saturating_sub(metrics.estimated_bytes)
        };
        self.charge_retained(delta_bytes)?;

        add_mut_checked(
            holder,
            path_items,
            clone_value_iteratively(value),
            PointerFlags::RECURSIVE_KEY_CREATION,
        )?;
        *metrics = next_metrics;
        Ok(())
    }

    /// Recursively compares `original` and `new`, returning `(rearranged_new, optional_merge_patch_node)`.
    fn process(
        &mut self,
        original: &Value,
        new: &Value,
        path: &mut String,
        path_items: &mut Vec<String>,
        depth: usize,
    ) -> Result<(Value, Option<Value>), Error> {
        let max_depth = self.limits.effective_max_depth();
        if depth > max_depth {
            return Err(LimitError::DepthExceeded { limit: max_depth }.into());
        }
        self.budget.charge(1)?;

        let want_merge = !self.options.contains(DiffOptions::SKIP_JSON_MERGE_PATCH);
        let add_test_ops = !self.options.contains(DiffOptions::SKIP_TEST_OPS);
        let stop_on_diff = self.options.contains(DiffOptions::STOP_ON_DIFF);

        // Treat scalars OR container type transitions (Object <-> Array) as whole-value comparisons
        // so generated RFC 6902 and RFC 7396 patches always produce the exact target type.
        match (original, new) {
            (Value::Object(orig_map), Value::Object(new_map)) => {
                self.process_objects(orig_map, new_map, path, path_items, depth, want_merge)
            }
            (Value::Array(orig_arr), Value::Array(new_arr)) => {
                self.process_arrays(orig_arr, new_arr, path, path_items, depth, want_merge)
            }
            _ => {
                if !strict_scalar_eq(original, new) && !self.skip_paths.contains(path.as_str()) {
                    self.modified_cnt += 1;
                    if stop_on_diff {
                        return Ok((Value::Null, None));
                    }

                    let orig_metrics = measure_value(original, &self.limits)?;
                    let new_metrics = measure_value(new, &self.limits)?;
                    let orig_bytes = orig_metrics.estimated_bytes;
                    let new_bytes = new_metrics.estimated_bytes;
                    self.charge_retained(path.len().saturating_add(16))?;
                    self.modified_paths.push(path.clone());

                    if add_test_ops {
                        self.push_patch_op(
                            PatchOp::test(path.clone(), clone_value_iteratively(original)),
                            orig_bytes,
                        )?;
                    }
                    self.push_patch_op(
                        PatchOp::replace(path.clone(), clone_value_iteratively(new)),
                        new_bytes,
                    )?;

                    let mut mod_orig = self.modified_original.take();
                    let mut mod_orig_m = self.modified_orig_metrics;
                    self.add_to_opt(&mut mod_orig, &mut mod_orig_m, path_items, original, orig_metrics)?;
                    self.modified_original = mod_orig;
                    self.modified_orig_metrics = mod_orig_m;

                    let mut mod_new = self.modified_new.take();
                    let mut mod_new_m = self.modified_new_metrics;
                    self.add_to_opt(&mut mod_new, &mut mod_new_m, path_items, new, new_metrics)?;
                    self.modified_new = mod_new;
                    self.modified_new_metrics = mod_new_m;

                    if self.options.contains(DiffOptions::COLLECT_MODIFIED_DIFF) {
                        self.charge_retained(
                            path.len().saturating_add(orig_bytes).saturating_add(new_bytes),
                        )?;
                        self.modified_diff.push(ModifiedPathDiff {
                            path: path.clone(),
                            original: clone_value_iteratively(original),
                            new: clone_value_iteratively(new),
                        });
                    }

                    let merge_node = if want_merge {
                        self.charge_retained(new_bytes)?;
                        Some(clone_value_iteratively(new))
                    } else {
                        None
                    };
                    return Ok((clone_value_iteratively(new), merge_node));
                }
                Ok((clone_value_iteratively(new), None))
            }
        }
    }

    fn process_objects(
        &mut self,
        orig_map: &Map<String, Value>,
        new_map: &Map<String, Value>,
        path: &mut String,
        path_items: &mut Vec<String>,
        depth: usize,
        want_merge: bool,
    ) -> Result<(Value, Option<Value>), Error> {
        let stop_on_diff = self.options.contains(DiffOptions::STOP_ON_DIFF);
        let is_uri_fragment = self.options.contains(DiffOptions::JSON_URI_FRAGMENT_ID);

        let mut ordered_out = Map::with_capacity(new_map.len());
        let mut merge_obj = Map::new();

        for (orig_key, orig_val) in orig_map {
            if stop_on_diff && self.diff_cnt() > 0 {
                return Ok((Value::Null, None));
            }
            self.budget.charge(1)?;

            let saved_path_len = path.len();
            let escaped = JsonPointer::escape_segment(orig_key, is_uri_fragment);
            path.push('/');
            path.push_str(&escaped);
            path_items.push(orig_key.clone());

            if let Some(new_val) = new_map.get(orig_key) {
                let (child_rearranged, child_merge) =
                    self.process(orig_val, new_val, path, path_items, depth + 1)?;
                ordered_out.insert(orig_key.clone(), child_rearranged);
                if want_merge && let Some(m) = child_merge {
                    merge_obj.insert(orig_key.clone(), m);
                }
            } else {
                self.removed_cnt += 1;
                if stop_on_diff {
                    path.truncate(saved_path_len);
                    path_items.pop();
                    return Ok((Value::Null, None));
                }

                let orig_metrics = measure_value(orig_val, &self.limits)?;
                self.charge_retained(path.len().saturating_add(16))?;
                self.removed_paths.push(path.clone());
                self.push_patch_op(PatchOp::remove(path.clone()), 0)?;

                let mut rem = self.removed.take();
                let mut rem_m = self.removed_metrics;
                self.add_to_opt(&mut rem, &mut rem_m, path_items, orig_val, orig_metrics)?;
                self.removed = rem;
                self.removed_metrics = rem_m;

                if want_merge {
                    self.charge_retained(escaped_json_str_len(orig_key).saturating_add(6))?;
                    merge_obj.insert(orig_key.clone(), Value::Null);
                }
            }

            path.truncate(saved_path_len);
            path_items.pop();
        }

        // Additions: keys in `new_map` absent from `orig_map`, preserving `new_map` order.
        for (new_key, new_val) in new_map {
            if orig_map.contains_key(new_key) {
                continue;
            }
            self.budget.charge(1)?;
            self.added_cnt += 1;
            if stop_on_diff {
                return Ok((Value::Null, None));
            }

            ordered_out.insert(new_key.clone(), new_val.clone());

            let escaped = JsonPointer::escape_segment(new_key, is_uri_fragment);
            let saved_path_len = path.len();
            path.push('/');
            path.push_str(&escaped);
            path_items.push(new_key.clone());

            let val_metrics = measure_value(new_val, &self.limits)?;
            let val_bytes = val_metrics.estimated_bytes;
            self.charge_retained(path.len().saturating_add(16))?;
            self.added_paths.push(path.clone());

            let mut added = self.added.take();
            let mut added_m = self.added_metrics;
            self.add_to_opt(&mut added, &mut added_m, path_items, new_val, val_metrics)?;
            self.added = added;
            self.added_metrics = added_m;

            if want_merge {
                self.charge_retained(
                    escaped_json_str_len(new_key)
                        .saturating_add(val_bytes)
                        .saturating_add(2),
                )?;
                merge_obj.insert(new_key.clone(), clone_value_iteratively(new_val));
            }

            self.push_patch_op(
                PatchOp::add(path.clone(), clone_value_iteratively(new_val)),
                val_bytes,
            )?;

            path.truncate(saved_path_len);
            path_items.pop();
        }

        let merge_node = if want_merge && !merge_obj.is_empty() {
            Some(Value::Object(merge_obj))
        } else {
            None
        };

        Ok((Value::Object(ordered_out), merge_node))
    }

    fn process_arrays(
        &mut self,
        orig_arr: &[Value],
        new_arr: &[Value],
        path: &mut String,
        path_items: &mut Vec<String>,
        depth: usize,
        want_merge: bool,
    ) -> Result<(Value, Option<Value>), Error> {
        let stop_on_diff = self.options.contains(DiffOptions::STOP_ON_DIFF);
        let is_uri_fragment = self.options.contains(DiffOptions::JSON_URI_FRAGMENT_ID);
        let diff_cnt_before = self.diff_cnt();

        let rearranged_slots: Option<BTreeMap<usize, usize>> =
            if self.options.contains(DiffOptions::REARRANGE_ARRAYS) {
                Some(self.rearrange_array_indices(orig_arr, new_arr)?)
            } else {
                None
            };

        let mut consumed_new_slots: HashSet<usize> = HashSet::new();
        let mut ordered_out: Vec<Value> = Vec::with_capacity(new_arr.len());
        let mut removed_offset: usize = 0;

        for (orig_idx, orig_val) in orig_arr.iter().enumerate() {
            if stop_on_diff && self.diff_cnt() > 0 {
                return Ok((Value::Null, None));
            }
            self.budget.charge(1)?;

            let actual_idx = orig_idx.saturating_sub(removed_offset);
            let actual_key = actual_idx.to_string();
            let saved_path_len = path.len();
            path.push('/');
            path.push_str(&JsonPointer::escape_segment(&actual_key, is_uri_fragment));
            path_items.push(actual_key);

            let matched_new_val: Option<&Value> = match &rearranged_slots {
                Some(slots) => slots.get(&orig_idx).map(|&new_pos| {
                    consumed_new_slots.insert(orig_idx);
                    &new_arr[new_pos]
                }),
                None => new_arr.get(orig_idx).inspect(|_| {
                    consumed_new_slots.insert(orig_idx);
                }),
            };

            if let Some(new_val) = matched_new_val {
                // Inside an array, RFC 7396 merge patch replaces the entire array if anything
                // changes, so child merge patches are not needed.
                let (child_rearranged, _) = self.process(orig_val, new_val, path, path_items, depth + 1)?;
                ordered_out.push(child_rearranged);
            } else {
                self.removed_cnt += 1;
                if stop_on_diff {
                    path.truncate(saved_path_len);
                    path_items.pop();
                    return Ok((Value::Null, None));
                }

                let orig_metrics = measure_value(orig_val, &self.limits)?;
                self.charge_retained(path.len().saturating_add(16))?;
                self.removed_paths.push(path.clone());
                removed_offset += 1;
                self.push_patch_op(PatchOp::remove(path.clone()), 0)?;

                let mut rem = self.removed.take();
                let mut rem_m = self.removed_metrics;
                self.add_to_opt(&mut rem, &mut rem_m, path_items, orig_val, orig_metrics)?;
                self.removed = rem;
                self.removed_metrics = rem_m;
            }

            path.truncate(saved_path_len);
            path_items.pop();
        }

        // Remaining additions in `new` beyond `orig_arr` slots.
        let extra_entries: Vec<(usize, &Value)> = match &rearranged_slots {
            Some(slots) => slots
                .iter()
                .filter(|(slot, _)| !consumed_new_slots.contains(slot))
                .map(|(&slot, &new_pos)| (slot, &new_arr[new_pos]))
                .collect(),
            None => new_arr.iter().enumerate().skip(orig_arr.len()).collect(),
        };

        for (slot_idx, new_val) in extra_entries {
            self.budget.charge(1)?;
            self.added_cnt += 1;
            if stop_on_diff {
                return Ok((Value::Null, None));
            }

            ordered_out.push(new_val.clone());

            let key = slot_idx.to_string();
            let saved_path_len = path.len();
            path.push('/');
            path.push_str(&JsonPointer::escape_segment(&key, is_uri_fragment));
            path_items.push(key);

            let val_metrics = measure_value(new_val, &self.limits)?;
            let val_bytes = val_metrics.estimated_bytes;
            self.charge_retained(path.len().saturating_add(16))?;
            self.added_paths.push(path.clone());

            let mut added = self.added.take();
            let mut added_m = self.added_metrics;
            self.add_to_opt(&mut added, &mut added_m, path_items, new_val, val_metrics)?;
            self.added = added;
            self.added_metrics = added_m;

            self.push_patch_op(
                PatchOp::add(path.clone(), clone_value_iteratively(new_val)),
                val_bytes,
            )?;

            path.truncate(saved_path_len);
            path_items.pop();
        }

        let rearranged_arr = Value::Array(ordered_out);
        let merge_node = if want_merge && self.diff_cnt() > diff_cnt_before {
            let arr_metrics = measure_value(&rearranged_arr, &self.limits)?;
            self.charge_retained(arr_metrics.estimated_bytes)?;
            let merge_arr = match &rearranged_slots {
                Some(slots) => Value::Array(
                    slots
                        .values()
                        .map(|&i| clone_value_iteratively(&new_arr[i]))
                        .collect(),
                ),
                None => Value::Array(new_arr.iter().map(clone_value_iteratively).collect()),
            };
            Some(merge_arr)
        } else {
            None
        };

        Ok((rearranged_arr, merge_node))
    }

    /// Mirrors `JsonDiff::rearrangeArray`, returning a `BTreeMap<target_slot, index_in_new>`
    /// without cloning values during matching.
    fn rearrange_array_indices(
        &mut self,
        original: &[Value],
        new: &[Value],
    ) -> Result<BTreeMap<usize, usize>, Error> {
        let Some(first_obj) = original.first().and_then(Value::as_object) else {
            return self.rearrange_equal_item_indices(original, new);
        };

        let mut unique_key: Option<String> = None;
        let mut unique_idx: HashMap<Vec<u8>, usize> = HashMap::new();

        for (key, first_val) in first_obj {
            self.budget.charge(1)?;
            if first_val.is_array() {
                continue;
            }

            let mut key_is_unique = true;
            unique_idx.clear();

            for (idx, item) in original.iter().enumerate() {
                self.budget.charge(1)?;
                let Some(item_obj) = item.as_object() else {
                    return Ok(default_index_slots(new.len()));
                };
                let Some(val) = item_obj.get(key).filter(|v| !v.is_null()) else {
                    key_is_unique = false;
                    break;
                };
                if val.is_array() {
                    key_is_unique = false;
                    break;
                }
                let lookup_key = self.unique_key_bytes(val)?;
                if unique_idx.contains_key(&lookup_key) {
                    key_is_unique = false;
                    break;
                }
                unique_idx.insert(lookup_key, idx);
            }

            if key_is_unique {
                unique_key = Some(key.clone());
                break;
            }
        }

        let Some(ukey) = unique_key else {
            return self.rearrange_equal_item_indices(original, new);
        };

        let mut new_rearranged: BTreeMap<usize, usize> = BTreeMap::new();
        let mut changed_items: Vec<usize> = Vec::new();

        for (new_pos, item) in new.iter().enumerate() {
            self.budget.charge(1)?;
            let Some(item_obj) = item.as_object() else {
                return Ok(default_index_slots(new.len()));
            };
            let Some(val) = item_obj.get(&ukey) else {
                return Ok(default_index_slots(new.len()));
            };
            if val.is_array() {
                return Ok(default_index_slots(new.len()));
            }
            let lookup_key = self.unique_key_bytes(val)?;
            if let Some(&idx) = unique_idx.get(&lookup_key) {
                if new_rearranged.contains_key(&idx) {
                    return Ok(default_index_slots(new.len()));
                }
                new_rearranged.insert(idx, new_pos);
            } else {
                changed_items.push(new_pos);
            }
        }

        let mut slot = 0usize;
        for new_pos in changed_items {
            while new_rearranged.contains_key(&slot) {
                self.budget.charge(1)?;
                slot += 1;
            }
            new_rearranged.insert(slot, new_pos);
        }

        Ok(new_rearranged)
    }

    /// Mirrors `JsonDiff::rearrangeEqualItems`, returning `BTreeMap<target_slot, index_in_new>`.
    fn rearrange_equal_item_indices(
        &mut self,
        original: &[Value],
        new: &[Value],
    ) -> Result<BTreeMap<usize, usize>, Error> {
        let mut orig_idx: HashMap<Vec<u8>, VecDeque<usize>> = HashMap::with_capacity(original.len());
        for (i, item) in original.iter().enumerate() {
            self.budget.charge(1)?;
            let hash = self.hash_item(item)?;
            orig_idx.entry(hash).or_default().push_back(i);
        }

        let mut new_rearranged: BTreeMap<usize, usize> = BTreeMap::new();
        let mut changed_items: Vec<usize> = Vec::new();

        for (new_pos, item) in new.iter().enumerate() {
            self.budget.charge(1)?;
            let hash = self.hash_item(item)?;
            if let Some(queue) = orig_idx.get_mut(&hash)
                && let Some(j) = queue.pop_front()
            {
                new_rearranged.insert(j, new_pos);
                continue;
            }
            changed_items.push(new_pos);
        }

        let mut slot = 0usize;
        for new_pos in changed_items {
            while new_rearranged.contains_key(&slot) {
                self.budget.charge(1)?;
                slot += 1;
            }
            new_rearranged.insert(slot, new_pos);
        }

        Ok(new_rearranged)
    }

    fn hash_item(&mut self, value: &Value) -> Result<Vec<u8>, Error> {
        let options = self.options;
        let limits = self.limits;
        let hasher = self
            .json_hash
            .get_or_insert_with(|| JsonHash::with_limits(options, limits));
        let mut hash_buf_bytes = self.retained_bytes;
        let out = hasher.xor_hash_with_budget(value, "", &mut self.budget, &mut hash_buf_bytes)?;
        self.retained_bytes = hash_buf_bytes;
        Ok(out)
    }

    fn unique_key_bytes(&mut self, val: &Value) -> Result<Vec<u8>, Error> {
        match val {
            Value::Object(_) => self.hash_item(val),
            Value::Null => Ok(Vec::new()),
            Value::Bool(true) => Ok(b"1".to_vec()),
            Value::Bool(false) => Ok(b"0".to_vec()),
            Value::String(s) => Ok(s.as_bytes().to_vec()),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(i.to_string().into_bytes())
                } else if let Some(u) = n.as_u64() {
                    Ok(u.to_string().into_bytes())
                } else if let Some(f) = n.as_f64() {
                    if f.is_finite() {
                        Ok((f as i64).to_string().into_bytes())
                    } else {
                        Ok(n.to_string().into_bytes())
                    }
                } else {
                    Ok(n.to_string().into_bytes())
                }
            }
            Value::Array(_) => Ok(Vec::new()),
        }
    }
}

fn default_index_slots(len: usize) -> BTreeMap<usize, usize> {
    (0..len).map(|i| (i, i)).collect()
}

/// Mirrors PHP `$original === $new` for scalars (distinguishing int `1` from float `1.0`).
fn strict_scalar_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(ix), Some(iy)) = (x.as_i64(), y.as_i64()) {
                ix == iy
            } else if let (Some(ux), Some(uy)) = (x.as_u64(), y.as_u64()) {
                ux == uy
            } else if x.is_f64() && y.is_f64() {
                x.as_f64() == y.as_f64()
            } else {
                false
            }
        }
        _ => false,
    }
}
