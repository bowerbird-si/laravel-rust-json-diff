// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 6902 JSON Patch representation, import/export, and bounded atomic application.

use crate::diff::{DiffOptions, JsonDiff};
use crate::error::{Error, JsonPointerError, LimitError, PathField};
use crate::limits::{Limits, check_growth, measure_value};
use crate::pointer::{JsonPointer, PointerFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::ops::{BitOr, BitOrAssign};

/// Option bitflags for [`JsonPatch::apply`].
///
/// Mirrors the `JsonPatch::*` constants in `swaggest/json-diff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PatchFlags(u32);

impl PatchFlags {
    /// No flags set.
    pub const NONE: Self = Self(0);

    /// Disallow converting an empty array `[]` to an object `{}` on key creation
    /// (`JsonPatch::STRICT_MODE`).
    pub const STRICT_MODE: Self = Self(2);

    /// Accepted for API familiarity with PHP `JsonPatch::TOLERATE_ASSOCIATIVE_ARRAYS`.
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

    pub(crate) const fn to_pointer_flags(self) -> PointerFlags {
        let mut flags = PointerFlags::NONE;
        if self.contains(Self::STRICT_MODE) {
            flags = flags.union(PointerFlags::STRICT_MODE);
        }
        if self.contains(Self::TOLERATE_ASSOCIATIVE_ARRAYS) {
            flags = flags.union(PointerFlags::TOLERATE_ASSOCIATIVE_ARRAYS);
        }
        flags
    }
}

impl BitOr for PatchFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOrAssign for PatchFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// A single RFC 6902 JSON Patch operation.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonPatch\{Add, Remove, Replace, Move, Copy, Test}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
#[non_exhaustive]
pub enum PatchOp {
    /// RFC 6902 §4.1 `add` operation (`Swaggest\JsonDiff\JsonPatch\Add`).
    Add {
        /// Target JSON Pointer.
        path: String,
        /// Value to insert or assign.
        value: Value,
    },
    /// RFC 6902 §4.2 `remove` operation (`Swaggest\JsonDiff\JsonPatch\Remove`).
    Remove {
        /// Target JSON Pointer.
        path: String,
    },
    /// RFC 6902 §4.3 `replace` operation (`Swaggest\JsonDiff\JsonPatch\Replace`).
    Replace {
        /// Target JSON Pointer.
        path: String,
        /// Replacement value.
        value: Value,
    },
    /// RFC 6902 §4.4 `move` operation (`Swaggest\JsonDiff\JsonPatch\Move`).
    Move {
        /// Source JSON Pointer.
        from: String,
        /// Destination JSON Pointer.
        path: String,
    },
    /// RFC 6902 §4.5 `copy` operation (`Swaggest\JsonDiff\JsonPatch\Copy`).
    Copy {
        /// Source JSON Pointer.
        from: String,
        /// Destination JSON Pointer.
        path: String,
    },
    /// RFC 6902 §4.6 `test` operation (`Swaggest\JsonDiff\JsonPatch\Test`).
    Test {
        /// Target JSON Pointer.
        path: String,
        /// Expected value.
        value: Value,
    },
}

impl PatchOp {
    /// Creates an `add` operation.
    #[must_use]
    pub fn add(path: impl Into<String>, value: Value) -> Self {
        Self::Add {
            path: path.into(),
            value,
        }
    }

    /// Creates a `remove` operation.
    #[must_use]
    pub fn remove(path: impl Into<String>) -> Self {
        Self::Remove { path: path.into() }
    }

    /// Creates a `replace` operation.
    #[must_use]
    pub fn replace(path: impl Into<String>, value: Value) -> Self {
        Self::Replace {
            path: path.into(),
            value,
        }
    }

    /// Creates a `move` operation.
    #[must_use]
    pub fn r#move(from: impl Into<String>, path: impl Into<String>) -> Self {
        Self::Move {
            from: from.into(),
            path: path.into(),
        }
    }

    /// Creates a `copy` operation.
    #[must_use]
    pub fn copy(from: impl Into<String>, path: impl Into<String>) -> Self {
        Self::Copy {
            from: from.into(),
            path: path.into(),
        }
    }

    /// Creates a `test` operation.
    #[must_use]
    pub fn test(path: impl Into<String>, value: Value) -> Self {
        Self::Test {
            path: path.into(),
            value,
        }
    }

    /// Returns the RFC 6902 operation name (`"add"`, `"remove"`, `"replace"`, `"move"`, `"copy"`,
    /// or `"test"`).
    #[must_use]
    pub const fn op_name(&self) -> &'static str {
        match self {
            Self::Add { .. } => "add",
            Self::Remove { .. } => "remove",
            Self::Replace { .. } => "replace",
            Self::Move { .. } => "move",
            Self::Copy { .. } => "copy",
            Self::Test { .. } => "test",
        }
    }

    /// Returns the operation's target `"path"`.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Add { path, .. }
            | Self::Remove { path }
            | Self::Replace { path, .. }
            | Self::Move { path, .. }
            | Self::Copy { path, .. }
            | Self::Test { path, .. } => path,
        }
    }

    /// Returns the operation's source `"from"` pointer for `move` and `copy`, or `None`.
    #[must_use]
    pub fn from_path(&self) -> Option<&str> {
        match self {
            Self::Move { from, .. } | Self::Copy { from, .. } => Some(from),
            _ => None,
        }
    }

    /// Returns the operation's `"value"` for `add`, `replace`, and `test`, or `None`.
    #[must_use]
    pub fn value(&self) -> Option<&Value> {
        match self {
            Self::Add { value, .. } | Self::Replace { value, .. } | Self::Test { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Serializes this operation to a [`Value`] object matching PHP `JsonPatch::export`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        match self {
            Self::Add { path, value } => {
                map.insert("value".to_owned(), value.clone());
                map.insert("op".to_owned(), Value::String("add".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Remove { path } => {
                map.insert("op".to_owned(), Value::String("remove".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Replace { path, value } => {
                map.insert("value".to_owned(), value.clone());
                map.insert("op".to_owned(), Value::String("replace".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Move { from, path } => {
                map.insert("from".to_owned(), Value::String(from.clone()));
                map.insert("op".to_owned(), Value::String("move".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Copy { from, path } => {
                map.insert("from".to_owned(), Value::String(from.clone()));
                map.insert("op".to_owned(), Value::String("copy".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Test { path, value } => {
                map.insert("value".to_owned(), value.clone());
                map.insert("op".to_owned(), Value::String("test".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
        }
        Value::Object(map)
    }
}

/// An RFC 6902 JSON Patch document.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonPatch`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JsonPatch {
    flags: PatchFlags,
    operations: Vec<PatchOp>,
}

impl JsonPatch {
    /// Creates an empty `JsonPatch`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an operation to the patch.
    ///
    /// Mirrors `JsonPatch::op(OpPath $op)`.
    pub fn op(&mut self, operation: PatchOp) -> &mut Self {
        self.operations.push(operation);
        self
    }

    /// Sets application flags (such as [`PatchFlags::STRICT_MODE`]).
    ///
    /// Mirrors `JsonPatch::setFlags($options)`.
    pub fn set_flags(&mut self, flags: PatchFlags) -> &mut Self {
        self.flags = flags;
        self
    }

    /// Returns the currently configured [`PatchFlags`].
    #[must_use]
    pub const fn flags(&self) -> PatchFlags {
        self.flags
    }

    /// Returns the ordered list of operations in this patch.
    #[must_use]
    pub fn operations(&self) -> &[PatchOp] {
        &self.operations
    }

    /// Returns `true` if this patch contains no operations.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Returns the number of operations in this patch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.operations.len()
    }

    /// Imports a `JsonPatch` from a JSON array [`Value`] using default [`Limits`].
    ///
    /// Mirrors `JsonPatch::import(array $data)`.
    pub fn import(data: &Value) -> Result<Self, Error> {
        Self::import_with_limits(data, &Limits::default())
    }

    /// Imports a `JsonPatch` from a JSON array [`Value`] while enforcing `limits`.
    pub fn import_with_limits(data: &Value, limits: &Limits) -> Result<Self, Error> {
        let Some(ops) = data.as_array() else {
            return Err(Error::InvalidOperation {
                message: "Invalid patch document - should be a JSON array".to_owned(),
                operation: Box::new(data.clone()),
            });
        };

        if ops.len() > limits.max_patch_ops() {
            return Err(LimitError::PatchOpsExceeded {
                count: ops.len(),
                limit: limits.max_patch_ops(),
            }
            .into());
        }

        // Validate total patch value bounds upfront to reject oversized/deeply-nested untrusted patches.
        limits.validate_value(data)?;

        let mut patch = Self::new();
        for op_val in ops {
            let Some(obj) = op_val.as_object() else {
                return Err(Error::InvalidOperation {
                    message: "Invalid patch operation - should be a JSON object".to_owned(),
                    operation: Box::new(op_val.clone()),
                });
            };

            let op_field = match obj.get("op") {
                None | Some(Value::Null) => {
                    return Err(Error::MissingField {
                        field: "op".to_owned(),
                        operation: Box::new(op_val.clone()),
                    });
                }
                Some(Value::String(s)) => s.as_str(),
                Some(_) => {
                    return Err(Error::InvalidFieldType {
                        field: "op".to_owned(),
                        expected_type: "string".to_owned(),
                        operation: Box::new(op_val.clone()),
                    });
                }
            };

            let path_field = match obj.get("path") {
                None | Some(Value::Null) => {
                    return Err(Error::MissingField {
                        field: "path".to_owned(),
                        operation: Box::new(op_val.clone()),
                    });
                }
                Some(Value::String(s)) => s.clone(),
                Some(_) => {
                    return Err(Error::InvalidFieldType {
                        field: "path".to_owned(),
                        expected_type: "string".to_owned(),
                        operation: Box::new(op_val.clone()),
                    });
                }
            };

            let parsed = match op_field {
                "add" => {
                    let value = obj
                        .get("value")
                        .ok_or_else(|| Error::MissingField {
                            field: "value".to_owned(),
                            operation: Box::new(op_val.clone()),
                        })?
                        .clone();
                    PatchOp::Add {
                        path: path_field,
                        value,
                    }
                }
                "remove" => PatchOp::Remove { path: path_field },
                "replace" => {
                    let value = obj
                        .get("value")
                        .ok_or_else(|| Error::MissingField {
                            field: "value".to_owned(),
                            operation: Box::new(op_val.clone()),
                        })?
                        .clone();
                    PatchOp::Replace {
                        path: path_field,
                        value,
                    }
                }
                "test" => {
                    let value = obj
                        .get("value")
                        .ok_or_else(|| Error::MissingField {
                            field: "value".to_owned(),
                            operation: Box::new(op_val.clone()),
                        })?
                        .clone();
                    PatchOp::Test {
                        path: path_field,
                        value,
                    }
                }
                "copy" | "move" => {
                    let from_field = match obj.get("from") {
                        None | Some(Value::Null) => {
                            return Err(Error::MissingField {
                                field: "from".to_owned(),
                                operation: Box::new(op_val.clone()),
                            });
                        }
                        Some(Value::String(s)) => s.clone(),
                        Some(_) => {
                            return Err(Error::InvalidFieldType {
                                field: "from".to_owned(),
                                expected_type: "string".to_owned(),
                                operation: Box::new(op_val.clone()),
                            });
                        }
                    };
                    if op_field == "copy" {
                        PatchOp::Copy {
                            from: from_field,
                            path: path_field,
                        }
                    } else {
                        PatchOp::Move {
                            from: from_field,
                            path: path_field,
                        }
                    }
                }
                unknown => {
                    return Err(Error::UnknownOperation {
                        op: unknown.to_owned(),
                        operation: Box::new(op_val.clone()),
                    });
                }
            };

            patch.operations.push(parsed);
        }

        Ok(patch)
    }

    /// Parses and imports a `JsonPatch` directly from JSON text using default [`Limits`].
    pub fn from_json_str(json: &str) -> Result<Self, Error> {
        Self::from_json_str_with_limits(json, &Limits::default())
    }

    /// Parses and imports a `JsonPatch` directly from JSON text while enforcing `limits`.
    pub fn from_json_str_with_limits(json: &str, limits: &Limits) -> Result<Self, Error> {
        let value = limits.parse_json_str(json)?;
        Self::import_with_limits(&value, limits)
    }

    /// Exports this patch as a JSON array [`Value`].
    ///
    /// Mirrors `JsonPatch::export(JsonPatch $patch)` and `jsonSerialize()`.
    #[must_use]
    pub fn export(&self) -> Value {
        Value::Array(self.operations.iter().map(PatchOp::to_value).collect())
    }

    /// Applies this patch atomically to `original` using default [`Limits`].
    ///
    /// Mirrors `JsonPatch::apply(&$original, true)` (stop on first error).
    /// Per RFC 6902 §5, if any operation fails, `original` is left unmodified.
    pub fn apply(&self, original: &mut Value) -> Result<(), Error> {
        self.apply_with_limits(original, &Limits::default())
    }

    /// Applies this patch atomically to `original` while enforcing `limits`.
    ///
    /// Per RFC 6902 §5, if any operation fails or exceeds `limits`, `original` is left unmodified.
    pub fn apply_with_limits(&self, original: &mut Value, limits: &Limits) -> Result<(), Error> {
        if self.operations.len() > limits.max_patch_ops() {
            return Err(LimitError::PatchOpsExceeded {
                count: self.operations.len(),
                limit: limits.max_patch_ops(),
            }
            .into());
        }

        let mut metrics = limits.validate_value(original)?;
        let mut working = original.clone();
        let ptr_flags = self.flags.to_pointer_flags();

        for (op_index, operation) in self.operations.iter().enumerate() {
            metrics = apply_single_op(&mut working, operation, op_index, ptr_flags, metrics, limits)?;
        }

        *original = working;
        Ok(())
    }

    /// Applies all operations in sequence without stopping on operation errors, returning any
    /// errors encountered, using default [`Limits`].
    ///
    /// Mirrors `JsonPatch::apply(&$original, false)`.
    ///
    /// Hard resource [`LimitError`] violations abort immediately to prevent resource exhaustion.
    pub fn apply_continue_on_error(&self, original: &mut Value) -> Vec<Error> {
        self.apply_continue_on_error_with_limits(original, &Limits::default())
    }

    /// Applies all operations in sequence without stopping on operation errors while enforcing
    /// `limits`. Hard [`LimitError`] violations abort immediately and are appended to the returned
    /// error list.
    pub fn apply_continue_on_error_with_limits(&self, original: &mut Value, limits: &Limits) -> Vec<Error> {
        let mut errors = Vec::new();
        if self.operations.len() > limits.max_patch_ops() {
            errors.push(
                LimitError::PatchOpsExceeded {
                    count: self.operations.len(),
                    limit: limits.max_patch_ops(),
                }
                .into(),
            );
            return errors;
        }

        let mut metrics = match limits.validate_value(original) {
            Ok(m) => m,
            Err(e) => {
                errors.push(e.into());
                return errors;
            }
        };

        let ptr_flags = self.flags.to_pointer_flags();
        for (op_index, operation) in self.operations.iter().enumerate() {
            match apply_single_op(original, operation, op_index, ptr_flags, metrics, limits) {
                Ok(new_metrics) => metrics = new_metrics,
                Err(err) => {
                    let is_limit = matches!(
                        &err,
                        Error::LimitExceeded(_) | Error::Pointer(JsonPointerError::LimitExceeded(_))
                    ) || matches!(
                        &err,
                        Error::Path { source, .. }
                            if matches!(source.as_ref(), JsonPointerError::LimitExceeded(_))
                    );
                    errors.push(err);
                    if is_limit {
                        break;
                    }
                }
            }
        }
        errors
    }
}

impl Serialize for JsonPatch {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.export().serialize(serializer)
    }
}

fn wrap_path_err(err: JsonPointerError, operation: &PatchOp, field: PathField, op_index: usize) -> Error {
    if let JsonPointerError::LimitExceeded(limit_err) = err {
        return Error::LimitExceeded(limit_err);
    }
    Error::Path {
        message: err.to_string(),
        source: Box::new(err),
        operation: Box::new(operation.clone()),
        field,
        op_index,
    }
}

fn apply_single_op(
    doc: &mut Value,
    operation: &PatchOp,
    op_index: usize,
    ptr_flags: PointerFlags,
    current_metrics: crate::limits::ValueMetrics,
    limits: &Limits,
) -> Result<crate::limits::ValueMetrics, Error> {
    let path_items = JsonPointer::split_path_with_limits(operation.path(), limits)
        .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;

    match operation {
        PatchOp::Add { value, .. } => {
            let added_metrics = measure_value(value, limits)?;
            check_growth(current_metrics, added_metrics, path_items.len(), limits)?;
            JsonPointer::add_with_limits(doc, &path_items, value.clone(), ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(limits.validate_value(doc)?)
        }
        PatchOp::Copy { from, .. } => {
            let from_items = JsonPointer::split_path_with_limits(from, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            let borrowed = JsonPointer::get_with_limits(doc, &from_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            // Check amplification BEFORE cloning the subtree!
            let copied_metrics = measure_value(borrowed, limits)?;
            check_growth(current_metrics, copied_metrics, path_items.len(), limits)?;
            let cloned = borrowed.clone();
            JsonPointer::add_with_limits(doc, &path_items, cloned, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(limits.validate_value(doc)?)
        }
        PatchOp::Move { from, .. } => {
            let from_items = JsonPointer::split_path_with_limits(from, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;

            // RFC 6902 §4.4: `from` MUST NOT be a proper prefix of `path`.
            if path_items.len() > from_items.len() && path_items[..from_items.len()] == from_items {
                // Verify `from` exists first so missing-source errors still report `from`.
                let _ = JsonPointer::get_with_limits(doc, &from_items, limits)
                    .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
                return Err(wrap_path_err(
                    JsonPointerError::MoveIntoSelfChild,
                    operation,
                    PathField::Path,
                    op_index,
                ));
            }

            // Ensure `from` exists and validate target depth before mutating `doc`
            let borrowed = JsonPointer::get_with_limits(doc, &from_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            let moved_metrics = measure_value(borrowed, limits)?;
            if path_items.len().saturating_add(moved_metrics.depth) > limits.max_depth() {
                return Err(LimitError::DepthExceeded {
                    limit: limits.max_depth(),
                }
                .into());
            }

            // Use a temporary clone when mutating so a failing `add` never leaves `from` deleted in continue-on-error mode.
            let mut candidate = doc.clone();
            let removed = JsonPointer::remove_with_limits(&mut candidate, &from_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            JsonPointer::add_with_limits(&mut candidate, &path_items, removed, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let new_metrics = limits.validate_value(&candidate)?;
            *doc = candidate;
            Ok(new_metrics)
        }
        PatchOp::Remove { .. } => {
            JsonPointer::remove_with_limits(doc, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(limits.validate_value(doc)?)
        }
        PatchOp::Replace { value, .. } => {
            let _ = JsonPointer::get_with_limits(doc, &path_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let replacement_metrics = measure_value(value, limits)?;
            if path_items.len().saturating_add(replacement_metrics.depth) > limits.max_depth() {
                return Err(LimitError::DepthExceeded {
                    limit: limits.max_depth(),
                }
                .into());
            }
            let mut candidate = doc.clone();
            JsonPointer::remove_with_limits(&mut candidate, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            JsonPointer::add_with_limits(&mut candidate, &path_items, value.clone(), ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let new_metrics = limits.validate_value(&candidate)?;
            *doc = candidate;
            Ok(new_metrics)
        }
        PatchOp::Test { value, .. } => {
            let actual = JsonPointer::get_with_limits(doc, &path_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let diff = JsonDiff::with_limits::<&str>(
                value,
                actual,
                DiffOptions::STOP_ON_DIFF | DiffOptions::SKIP_JSON_PATCH | DiffOptions::SKIP_JSON_MERGE_PATCH,
                &[],
                limits,
            )?;
            if diff.diff_cnt() != 0 {
                return Err(Error::TestFailed {
                    operation: Box::new(operation.clone()),
                    actual: Box::new(actual.clone()),
                });
            }
            Ok(current_metrics)
        }
    }
}
