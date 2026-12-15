// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Unordered JSON diffing, key-order rearrangement, array rearrangement, and patch generation.

use crate::error::{Error, LimitError};
use crate::hash::JsonHash;
use crate::limits::Limits;
use crate::patch::{JsonPatch, PatchOp};
use crate::pointer::{JsonPointer, PointerFlags};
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

    added: Option<Value>,
    added_cnt: usize,
    added_paths: Vec<String>,

    removed: Option<Value>,
    removed_cnt: usize,
    removed_paths: Vec<String>,

    modified_original: Option<Value>,
    modified_new: Option<Value>,
    modified_cnt: usize,
    modified_paths: Vec<String>,
    modified_diff: Vec<ModifiedPathDiff>,

    rearranged: Value,
    json_patch: Option<JsonPatch>,
    json_hash: Option<JsonHash>,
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
        limits.validate_value(new)?;

        let json_patch = if options.contains(DiffOptions::SKIP_JSON_PATCH) {
            None
        } else {
            Some(JsonPatch::new())
        };

        let mut diff = Self {
            options,
            skip_paths: skip_paths.iter().map(|s| s.as_ref().to_owned()).collect(),
            limits: *limits,
            merge: None,
            added: None,
            added_cnt: 0,
            added_paths: Vec::new(),
            removed: None,
            removed_cnt: 0,
            removed_paths: Vec::new(),
            modified_original: None,
            modified_new: None,
            modified_cnt: 0,
            modified_paths: Vec::new(),
            modified_diff: Vec::new(),
            rearranged: Value::Null,
            json_patch,
            json_hash: None,
        };

        let mut path = if options.contains(DiffOptions::JSON_URI_FRAGMENT_ID) {
            String::from("#")
        } else {
            String::new()
        };
        let mut path_items: Vec<String> = Vec::new();

        diff.rearranged = diff.process(original, new, &mut path, &mut path_items, 0)?;

        if !new.is_null() && diff.merge.is_none() {
            diff.merge = Some(Value::Object(Map::new()));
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

    /// Returns the generated RFC 7396 JSON Merge Patch value.
    ///
    /// Mirrors `JsonDiff::getMergePatch()`.
    #[must_use]
    pub const fn merge_patch(&self) -> Option<&Value> {
        self.merge.as_ref()
    }

    fn add_to_opt(
        &self,
        target: &mut Option<Value>,
        path_items: &[String],
        value: Value,
    ) -> Result<(), Error> {
        let holder = target.get_or_insert(Value::Null);
        JsonPointer::add_with_limits(
            holder,
            path_items,
            value,
            PointerFlags::RECURSIVE_KEY_CREATION,
            &self.limits,
        )?;
        Ok(())
    }

    fn process(
        &mut self,
        original: &Value,
        new: &Value,
        path: &mut String,
        path_items: &mut Vec<String>,
        depth: usize,
    ) -> Result<Value, Error> {
        if depth > self.limits.max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: self.limits.max_depth(),
            }
            .into());
        }

        let mut merge = !self.options.contains(DiffOptions::SKIP_JSON_MERGE_PATCH);
        let add_test_ops = !self.options.contains(DiffOptions::SKIP_TEST_OPS);
        let stop_on_diff = self.options.contains(DiffOptions::STOP_ON_DIFF);

        if !is_container(original) || !is_container(new) {
            if !strict_scalar_eq(original, new) && !self.skip_paths.contains(path.as_str()) {
                self.modified_cnt += 1;
                if stop_on_diff {
                    return Ok(Value::Null);
                }
                self.modified_paths.push(path.clone());

                if let Some(patch) = &mut self.json_patch {
                    if add_test_ops {
                        patch.op(PatchOp::test(path.clone(), original.clone()));
                    }
                    patch.op(PatchOp::replace(path.clone(), new.clone()));
                }

                let mut mod_orig = self.modified_original.take();
                self.add_to_opt(&mut mod_orig, path_items, original.clone())?;
                self.modified_original = mod_orig;

                let mut mod_new = self.modified_new.take();
                self.add_to_opt(&mut mod_new, path_items, new.clone())?;
                self.modified_new = mod_new;

                if merge {
                    let mut m = self.merge.take();
                    self.add_to_opt(&mut m, path_items, new.clone())?;
                    self.merge = m;
                }

                if self.options.contains(DiffOptions::COLLECT_MODIFIED_DIFF) {
                    self.modified_diff.push(ModifiedPathDiff {
                        path: path.clone(),
                        original: original.clone(),
                        new: new.clone(),
                    });
                }
            }
            return Ok(new.clone());
        }

        // Both `original` and `new` are containers (Array or Object).
        let orig_is_array = original.is_array();
        let new_is_array = new.is_array();

        let rearranged_new_slots: Option<BTreeMap<usize, Value>> =
            if self.options.contains(DiffOptions::REARRANGE_ARRAYS) && orig_is_array && new_is_array {
                if let (Value::Array(orig_arr), Value::Array(new_arr)) = (original, new) {
                    Some(self.rearrange_array(orig_arr, new_arr)?)
                } else {
                    None
                }
            } else {
                None
            };

        // Build ordered key->value map for `new` (preserving insertion/index order).
        let mut new_entries: Vec<(String, Value)> = match (&rearranged_new_slots, new) {
            (Some(slots), _) => slots.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            (None, Value::Array(arr)) => arr
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            (None, Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => Vec::new(),
        };

        let new_for_merge: Value = match &rearranged_new_slots {
            Some(slots) => Value::Array(slots.values().cloned().collect()),
            None => new.clone(),
        };

        if merge && new_is_array != orig_is_array {
            merge = false;
            let mut m = self.merge.take();
            self.add_to_opt(&mut m, path_items, new_for_merge.clone())?;
            self.merge = m;
        }

        let is_uri_fragment = self.options.contains(DiffOptions::JSON_URI_FRAGMENT_ID);
        let diff_cnt_before = self.diff_cnt();
        let mut removed_offset: usize = 0;

        let mut ordered_out: Vec<(String, Value)> = Vec::new();

        // Build original entries list (borrowing values).
        let orig_entries: Vec<(String, Option<usize>, &Value)> = match original {
            Value::Array(arr) => arr
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), Some(i), v))
                .collect(),
            Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), None, v)).collect(),
            _ => Vec::new(),
        };

        // Fast index for looking up remaining keys in `new_entries`.
        let mut new_lookup: HashMap<String, usize> = HashMap::with_capacity(new_entries.len());
        for (pos, (k, _)) in new_entries.iter().enumerate() {
            new_lookup.insert(k.clone(), pos);
        }
        let mut consumed_new = vec![false; new_entries.len()];

        for (orig_key, orig_idx, orig_val) in orig_entries {
            if stop_on_diff && self.diff_cnt() > 0 {
                return Ok(Value::Null);
            }

            let saved_path_len = path.len();
            let actual_key = match orig_idx {
                Some(idx) if orig_is_array => idx.saturating_sub(removed_offset).to_string(),
                _ => orig_key.clone(),
            };

            path.push('/');
            path.push_str(&JsonPointer::escape_segment(&actual_key, is_uri_fragment));
            path_items.push(actual_key);

            if let Some(&pos) = new_lookup.get(&orig_key) {
                consumed_new[pos] = true;
                let new_val = new_entries[pos].1.clone();
                let child = self.process(orig_val, &new_val, path, path_items, depth + 1)?;
                ordered_out.push((orig_key, child));
            } else {
                self.removed_cnt += 1;
                if stop_on_diff {
                    path.truncate(saved_path_len);
                    path_items.pop();
                    return Ok(Value::Null);
                }
                self.removed_paths.push(path.clone());
                if orig_is_array {
                    removed_offset += 1;
                }

                if let Some(patch) = &mut self.json_patch {
                    patch.op(PatchOp::remove(path.clone()));
                }

                let mut rem = self.removed.take();
                self.add_to_opt(&mut rem, path_items, orig_val.clone())?;
                self.removed = rem;

                if merge {
                    let mut m = self.merge.take();
                    self.add_to_opt(&mut m, path_items, Value::Null)?;
                    self.merge = m;
                }
            }

            path.truncate(saved_path_len);
            path_items.pop();
        }

        if merge && orig_is_array && self.diff_cnt() > diff_cnt_before {
            let mut m = self.merge.take();
            self.add_to_opt(&mut m, path_items, new_for_merge)?;
            self.merge = m;
        }

        // Additions: entries in `new` not present in `original`, in their original order.
        for (pos, (key, value)) in new_entries.drain(..).enumerate() {
            if consumed_new[pos] {
                continue;
            }
            self.added_cnt += 1;
            if stop_on_diff {
                return Ok(Value::Null);
            }
            ordered_out.push((key.clone(), value.clone()));

            let add_path = format!("{}/{}", path, JsonPointer::escape_segment(&key, is_uri_fragment));
            path_items.push(key);

            let mut added = self.added.take();
            self.add_to_opt(&mut added, path_items, value.clone())?;
            self.added = added;

            if merge {
                let mut m = self.merge.take();
                self.add_to_opt(&mut m, path_items, value.clone())?;
                self.merge = m;
            }

            path_items.pop();
            self.added_paths.push(add_path.clone());

            if let Some(patch) = &mut self.json_patch {
                patch.op(PatchOp::add(add_path, value));
            }
        }

        if new_is_array {
            Ok(Value::Array(ordered_out.into_iter().map(|(_, v)| v).collect()))
        } else {
            let mut out_map = Map::with_capacity(ordered_out.len());
            for (k, v) in ordered_out {
                out_map.insert(k, v);
            }
            Ok(Value::Object(out_map))
        }
    }

    /// Mirrors `JsonDiff::rearrangeArray(array $original, array $new)`.
    fn rearrange_array(
        &mut self,
        original: &[Value],
        new: &[Value],
    ) -> Result<BTreeMap<usize, Value>, Error> {
        let Some(first_obj) = original.first().and_then(Value::as_object) else {
            return self.rearrange_equal_items(original, new);
        };

        let mut unique_key: Option<String> = None;
        let mut unique_idx: HashMap<Vec<u8>, usize> = HashMap::new();

        for (key, first_val) in first_obj {
            if first_val.is_array() {
                continue;
            }

            let mut key_is_unique = true;
            unique_idx.clear();

            for (idx, item) in original.iter().enumerate() {
                let Some(item_obj) = item.as_object() else {
                    return Ok(default_slots(new));
                };
                // PHP's `!isset($item->$key)` is true if missing OR null.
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
            return self.rearrange_equal_items(original, new);
        };

        let mut new_rearranged: BTreeMap<usize, Value> = BTreeMap::new();
        let mut changed_items: Vec<Value> = Vec::new();

        for item in new {
            let Some(item_obj) = item.as_object() else {
                return Ok(default_slots(new));
            };
            let Some(val) = item_obj.get(&ukey) else {
                return Ok(default_slots(new));
            };
            if val.is_array() {
                return Ok(default_slots(new));
            }
            let lookup_key = self.unique_key_bytes(val)?;
            if let Some(&idx) = unique_idx.get(&lookup_key) {
                if new_rearranged.contains_key(&idx) {
                    // Duplicate key in new array: abandon rearrangement.
                    return Ok(default_slots(new));
                }
                new_rearranged.insert(idx, item.clone());
            } else {
                changed_items.push(item.clone());
            }
        }

        let mut slot = 0usize;
        for item in changed_items {
            while new_rearranged.contains_key(&slot) {
                slot += 1;
            }
            new_rearranged.insert(slot, item);
        }

        Ok(new_rearranged)
    }

    /// Mirrors `JsonDiff::rearrangeEqualItems(array $original, array $new)`.
    fn rearrange_equal_items(
        &mut self,
        original: &[Value],
        new: &[Value],
    ) -> Result<BTreeMap<usize, Value>, Error> {
        let mut orig_idx: HashMap<Vec<u8>, VecDeque<usize>> = HashMap::with_capacity(original.len());
        for (i, item) in original.iter().enumerate() {
            let hash = self.hash_item(item)?;
            orig_idx.entry(hash).or_default().push_back(i);
        }

        let mut new_rearranged: BTreeMap<usize, Value> = BTreeMap::new();
        let mut changed_items: Vec<Value> = Vec::new();

        for item in new {
            let hash = self.hash_item(item)?;
            if let Some(queue) = orig_idx.get_mut(&hash)
                && let Some(j) = queue.pop_front()
            {
                new_rearranged.insert(j, item.clone());
                continue;
            }
            changed_items.push(item.clone());
        }

        let mut slot = 0usize;
        for item in changed_items {
            while new_rearranged.contains_key(&slot) {
                slot += 1;
            }
            new_rearranged.insert(slot, item);
        }

        Ok(new_rearranged)
    }

    fn hash_item(&mut self, value: &Value) -> Result<Vec<u8>, Error> {
        let hasher = self
            .json_hash
            .get_or_insert_with(|| JsonHash::with_limits(self.options, self.limits));
        hasher.xor_hash_unchecked(value, "")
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
                    // PHP truncates float array keys toward zero to int when indexing `$uniqueIdx[$float]`.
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

fn default_slots(items: &[Value]) -> BTreeMap<usize, Value> {
    items.iter().enumerate().map(|(i, v)| (i, v.clone())).collect()
}

const fn is_container(value: &Value) -> bool {
    matches!(value, Value::Object(_) | Value::Array(_))
}

/// Mirrors PHP `$original === $new` when at least one operand is not a container.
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
                // PHP distinguishes int `1` from float `1.0` with `===`.
                false
            }
        }
        _ => false,
    }
}
