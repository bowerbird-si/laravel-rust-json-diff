// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! RFC 6902 JSON Patch representation, import/export, and bounded atomic application.

use crate::error::{Error, JsonPointerError, LimitError, PathField, bound_token, value_kind};
use crate::limits::{
    Limits, ValueMetrics, WorkBudget, check_delta, clone_value_iteratively, drop_value_iteratively,
    json_values_equal, measure_value,
};
use crate::pointer::{
    JsonPointer, PointerFlags, add_mut_checked, parse_array_index_checked, parse_canonical_array_index,
    preflight_add,
};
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

    /// Allow RFC 6901 `#/...` URI fragment pointers in patch operations (disabled by default
    /// for strict RFC 6902 compliance; enabled automatically on patches produced by
    /// `JsonDiff` with `DiffOptions::JSON_URI_FRAGMENT_ID`).
    pub const ALLOW_URI_FRAGMENT_POINTERS: Self = Self(16);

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

    /// Returns the raw bitmask value.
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
#[derive(Debug, PartialEq, Serialize, Deserialize)]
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

impl Clone for PatchOp {
    fn clone(&self) -> Self {
        match self {
            Self::Add { path, value } => Self::Add {
                path: path.clone(),
                value: clone_value_iteratively(value),
            },
            Self::Remove { path } => Self::Remove { path: path.clone() },
            Self::Replace { path, value } => Self::Replace {
                path: path.clone(),
                value: clone_value_iteratively(value),
            },
            Self::Move { from, path } => Self::Move {
                from: from.clone(),
                path: path.clone(),
            },
            Self::Copy { from, path } => Self::Copy {
                from: from.clone(),
                path: path.clone(),
            },
            Self::Test { path, value } => Self::Test {
                path: path.clone(),
                value: clone_value_iteratively(value),
            },
        }
    }
}

impl Drop for PatchOp {
    fn drop(&mut self) {
        match self {
            Self::Add { value, .. } | Self::Replace { value, .. } | Self::Test { value, .. } => {
                let owned = std::mem::replace(value, Value::Null);
                drop_value_iteratively(owned);
            }
            Self::Remove { .. } | Self::Move { .. } | Self::Copy { .. } => {}
        }
    }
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
                map.insert("value".to_owned(), clone_value_iteratively(value));
                map.insert("op".to_owned(), Value::String("add".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Remove { path } => {
                map.insert("op".to_owned(), Value::String("remove".to_owned()));
                map.insert("path".to_owned(), Value::String(path.clone()));
            }
            Self::Replace { path, value } => {
                map.insert("value".to_owned(), clone_value_iteratively(value));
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
                map.insert("value".to_owned(), clone_value_iteratively(value));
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
    ///
    /// Validates structure, operation count, depth, nodes, and bytes before cloning any operation
    /// payloads.
    pub fn import_with_limits(data: &Value, limits: &Limits) -> Result<Self, Error> {
        let Some(ops) = data.as_array() else {
            return Err(Error::InvalidOperation {
                message: "Invalid patch document - should be a JSON array",
                op_index: None,
            });
        };

        if ops.len() > limits.max_patch_ops() {
            return Err(LimitError::PatchOpsExceeded {
                count: ops.len(),
                limit: limits.max_patch_ops(),
            }
            .into());
        }

        // Validate total patch value bounds upfront without cloning untrusted inputs.
        limits.validate_value(data)?;

        let mut patch = Self::new();
        for (op_index, op_val) in ops.iter().enumerate() {
            let Some(obj) = op_val.as_object() else {
                return Err(Error::InvalidOperation {
                    message: "Invalid patch operation - should be a JSON object",
                    op_index: Some(op_index),
                });
            };

            let op_field = match obj.get("op") {
                None | Some(Value::Null) => {
                    return Err(Error::MissingField {
                        field: "op",
                        op_index,
                    });
                }
                Some(Value::String(s)) => s.as_str(),
                Some(_) => {
                    return Err(Error::InvalidFieldType {
                        field: "op",
                        expected_type: "string",
                        op_index,
                    });
                }
            };

            let path_field = match obj.get("path") {
                None | Some(Value::Null) => {
                    return Err(Error::MissingField {
                        field: "path",
                        op_index,
                    });
                }
                Some(Value::String(s)) => s.clone(),
                Some(_) => {
                    return Err(Error::InvalidFieldType {
                        field: "path",
                        expected_type: "string",
                        op_index,
                    });
                }
            };

            let parsed = match op_field {
                "add" => {
                    let value = obj
                        .get("value")
                        .ok_or(Error::MissingField {
                            field: "value",
                            op_index,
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
                        .ok_or(Error::MissingField {
                            field: "value",
                            op_index,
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
                        .ok_or(Error::MissingField {
                            field: "value",
                            op_index,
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
                                field: "from",
                                op_index,
                            });
                        }
                        Some(Value::String(s)) => s.clone(),
                        Some(_) => {
                            return Err(Error::InvalidFieldType {
                                field: "from",
                                expected_type: "string",
                                op_index,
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
                        op: bound_token(unknown),
                        op_index,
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
        let mut budget = WorkBudget::new(limits);
        let mut working = original.clone();
        let allow_uri = self.flags.contains(PatchFlags::ALLOW_URI_FRAGMENT_POINTERS);
        let ptr_flags = self.flags.to_pointer_flags();

        for (op_index, operation) in self.operations.iter().enumerate() {
            metrics = match apply_single_op(
                &mut working,
                operation,
                op_index,
                ptr_flags,
                allow_uri,
                metrics,
                limits,
                &mut budget,
            ) {
                Ok(next) => next,
                Err(err) => {
                    drop_value_iteratively(working);
                    return Err(err);
                }
            };
        }

        let old = std::mem::replace(original, working);
        drop_value_iteratively(old);
        Ok(())
    }

    /// Applies all operations in sequence without stopping on operation errors, returning any
    /// errors encountered, using default [`Limits`].
    ///
    /// Mirrors `JsonPatch::apply(&$original, false)`.
    ///
    /// Each operation is transactional: a failing operation or hard [`LimitError`] does not
    /// partially modify `original`, and hard resource limit violations abort remaining operations
    /// immediately.
    pub fn apply_continue_on_error(&self, original: &mut Value) -> Vec<Error> {
        self.apply_continue_on_error_with_limits(original, &Limits::default())
    }

    /// Applies all operations in sequence without stopping on operation errors while enforcing
    /// `limits`. Hard [`LimitError`] violations abort immediately without committing the
    /// violating operation.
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

        let mut budget = WorkBudget::new(limits);
        let allow_uri = self.flags.contains(PatchFlags::ALLOW_URI_FRAGMENT_POINTERS);
        let ptr_flags = self.flags.to_pointer_flags();
        let diag_limit = limits.max_document_bytes();
        let mut diag_bytes: usize = 0;

        for (op_index, operation) in self.operations.iter().enumerate() {
            match apply_single_op(
                original,
                operation,
                op_index,
                ptr_flags,
                allow_uri,
                metrics,
                limits,
                &mut budget,
            ) {
                Ok(new_metrics) => metrics = new_metrics,
                Err(err) => {
                    let is_limit = is_limit_error(&err);
                    let err_bytes = err.to_string().len().saturating_add(64);
                    diag_bytes = diag_bytes.saturating_add(err_bytes);
                    if !is_limit && diag_bytes > diag_limit {
                        errors.push(LimitError::DiagnosticsBudgetExceeded { limit: diag_limit }.into());
                        break;
                    }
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

fn is_limit_error(err: &Error) -> bool {
    matches!(
        err,
        Error::LimitExceeded(_) | Error::Pointer(JsonPointerError::LimitExceeded(_))
    ) || matches!(
        err,
        Error::Path { source, .. }
            if matches!(source.as_ref(), JsonPointerError::LimitExceeded(_))
    )
}

fn split_patch_pointer(
    pointer: &str,
    allow_uri: bool,
    limits: &Limits,
) -> Result<Vec<String>, JsonPointerError> {
    if allow_uri {
        JsonPointer::split_path_with_limits(pointer, limits)
    } else {
        JsonPointer::split_json_string_path_with_limits(pointer, limits)
    }
}

fn wrap_path_err(err: JsonPointerError, operation: &PatchOp, field: PathField, op_index: usize) -> Error {
    if let JsonPointerError::LimitExceeded(limit_err) = err {
        return Error::LimitExceeded(limit_err);
    }
    let field_path = match field {
        PathField::Path => operation.path(),
        PathField::From => operation.from_path().unwrap_or(""),
    };
    Error::Path {
        message: err.to_string(),
        source: Box::new(err),
        op: operation.op_name(),
        path: bound_token(field_path),
        field,
        op_index,
    }
}

/// Estimates array insert shift steps for charging against [`WorkBudget`].
fn array_insert_shift_steps(doc: &Value, segments: &[String], limits: &Limits) -> usize {
    if segments.is_empty() {
        return 1;
    }
    let Ok(parent) = JsonPointer::get_with_limits(doc, &segments[..segments.len() - 1], limits) else {
        return 1;
    };
    if let Value::Array(arr) = parent {
        let leaf = &segments[segments.len() - 1];
        if let Some(idx) = parse_canonical_array_index(leaf)
            && idx < arr.len()
        {
            return arr.len().saturating_sub(idx).max(1);
        }
    }
    1
}

/// Estimates removal shift steps (for array tail shifts and ordered-map `shift_remove`) BEFORE
/// mutating `doc`.
fn remove_shift_steps(doc: &Value, segments: &[String], limits: &Limits) -> usize {
    if segments.is_empty() {
        return 1;
    }
    let Ok(parent) = JsonPointer::get_with_limits(doc, &segments[..segments.len() - 1], limits) else {
        return 1;
    };
    match parent {
        Value::Array(arr) => {
            let leaf = &segments[segments.len() - 1];
            if let Some(idx) = parse_canonical_array_index(leaf)
                && idx < arr.len()
            {
                return arr.len().saturating_sub(idx).max(1);
            }
            1
        }
        Value::Object(map) => map.len().max(1),
        _ => 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_single_op(
    doc: &mut Value,
    operation: &PatchOp,
    op_index: usize,
    ptr_flags: PointerFlags,
    allow_uri: bool,
    current_metrics: ValueMetrics,
    limits: &Limits,
    budget: &mut WorkBudget,
) -> Result<ValueMetrics, Error> {
    budget.charge(1)?;
    let path_items = split_patch_pointer(operation.path(), allow_uri, limits)
        .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;

    match operation {
        PatchOp::Add { value, .. } => {
            // Measure borrowed value and run exact destination preflight BEFORE cloning.
            let val_metrics = measure_value(value, limits)?;
            budget.charge(val_metrics.nodes.saturating_add(array_insert_shift_steps(
                doc,
                &path_items,
                limits,
            )))?;
            let preflight = preflight_add(doc, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            if preflight.skip_write {
                return Ok(current_metrics);
            }
            let next_metrics =
                preflight.project_metrics(current_metrics, val_metrics, path_items.len(), limits)?;
            add_mut_checked(doc, &path_items, clone_value_iteratively(value), ptr_flags)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(next_metrics)
        }
        PatchOp::Copy { from, .. } => {
            let from_items = split_patch_pointer(from, allow_uri, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            let borrowed = JsonPointer::get_with_limits(doc, &from_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;
            // Validate subtree size and exact destination delta BEFORE cloning to stop copy bombs
            // and credit root/member overwrites accurately!
            let copied_metrics = measure_value(borrowed, limits)?;
            budget.charge(copied_metrics.nodes.saturating_add(array_insert_shift_steps(
                doc,
                &path_items,
                limits,
            )))?;
            let preflight = preflight_add(doc, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            if preflight.skip_write {
                return Ok(current_metrics);
            }
            let next_metrics =
                preflight.project_metrics(current_metrics, copied_metrics, path_items.len(), limits)?;

            let cloned = clone_value_iteratively(borrowed);
            add_mut_checked(doc, &path_items, cloned, ptr_flags)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(next_metrics)
        }
        PatchOp::Move { from, .. } => {
            let from_items = split_patch_pointer(from, allow_uri, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;

            if from_items.is_empty() {
                return Err(wrap_path_err(
                    JsonPointerError::CannotRemoveRoot,
                    operation,
                    PathField::From,
                    op_index,
                ));
            }

            // Ensure `from` exists first so missing-source errors always report `from`.
            let borrowed = JsonPointer::get_with_limits(doc, &from_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;

            // RFC 6902 §4.4: `from` MUST NOT be a proper prefix of `path`.
            if path_items.len() > from_items.len() && path_items[..from_items.len()] == from_items {
                return Err(wrap_path_err(
                    JsonPointerError::MoveIntoSelfChild,
                    operation,
                    PathField::Path,
                    op_index,
                ));
            }

            // Self-move (`from == path`) is a validated no-op (checked BEFORE measuring `from`).
            if from_items == path_items {
                return Ok(current_metrics);
            }

            let moved_metrics = measure_value(borrowed, limits)?;
            let max_depth = limits.effective_max_depth();
            if path_items.len().saturating_add(moved_metrics.depth) > max_depth {
                return Err(LimitError::DepthExceeded { limit: max_depth }.into());
            }

            // Charge source measurement + removal shift + insertion shift BEFORE mutating `doc`.
            let rem_shift = remove_shift_steps(doc, &from_items, limits);
            let ins_shift = array_insert_shift_steps(doc, &path_items, limits);
            budget.charge(
                moved_metrics
                    .nodes
                    .saturating_add(rem_shift)
                    .saturating_add(ins_shift),
            )?;

            // Preflight destination reachability BEFORE removing `from`.
            preflight_move_destination(doc, &from_items, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;

            let (removed, cost) = JsonPointer::remove_unchecked_holder(doc, &from_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::From, op_index))?;

            let after_remove_metrics = ValueMetrics {
                nodes: current_metrics.nodes.saturating_sub(moved_metrics.nodes),
                estimated_bytes: current_metrics
                    .estimated_bytes
                    .saturating_sub(moved_metrics.estimated_bytes)
                    .saturating_sub(cost.overhead_bytes),
                depth: current_metrics.depth,
            };

            // Validate post-removal destination reachability AND byte/node/depth budget BEFORE
            // committing; if anything fails, restore `removed` back to `from_items` so continue
            // mode never loses data on a failed move!
            let preflight = match preflight_add(doc, &path_items, ptr_flags, limits) {
                Ok(p) => p,
                Err(e) => {
                    JsonPointer::restore_removed_at(doc, &from_items, removed);
                    return Err(wrap_path_err(e, operation, PathField::Path, op_index));
                }
            };
            let next_metrics = match preflight.project_metrics(
                after_remove_metrics,
                moved_metrics,
                path_items.len(),
                limits,
            ) {
                Ok(m) => m,
                Err(e) => {
                    JsonPointer::restore_removed_at(doc, &from_items, removed);
                    return Err(e.into());
                }
            };

            add_mut_checked(doc, &path_items, removed, ptr_flags)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            Ok(next_metrics)
        }
        PatchOp::Remove { .. } => {
            let borrowed = JsonPointer::get_with_limits(doc, &path_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let removed_metrics = measure_value(borrowed, limits)?;
            // Charge measurement + shift work BEFORE mutating `doc` so continue mode never
            // deletes an element when hitting `WorkBudgetExceeded`.
            let rem_shift = remove_shift_steps(doc, &path_items, limits);
            budget.charge(removed_metrics.nodes.saturating_add(rem_shift))?;
            let (removed, cost) = JsonPointer::remove_unchecked_holder(doc, &path_items, ptr_flags, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            drop_value_iteratively(removed);
            Ok(ValueMetrics {
                nodes: current_metrics.nodes.saturating_sub(removed_metrics.nodes),
                estimated_bytes: current_metrics
                    .estimated_bytes
                    .saturating_sub(removed_metrics.estimated_bytes)
                    .saturating_sub(cost.overhead_bytes),
                depth: current_metrics.depth,
            })
        }
        PatchOp::Replace { value, .. } => {
            let replacement_metrics = measure_value(value, limits)?;
            budget.charge(replacement_metrics.nodes)?;

            // Locate existing slot mutably in place (preserves object key order and avoids
            // whole-document cloning!).
            let existing = get_mut_slot(doc, &path_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let old_metrics = measure_value(existing, limits)?;

            let next_metrics = check_delta(
                current_metrics,
                Some(old_metrics),
                replacement_metrics,
                0,
                path_items.len(),
                limits,
            )?;

            let old = std::mem::replace(existing, value.clone());
            drop_value_iteratively(old);
            Ok(next_metrics)
        }
        PatchOp::Test { value, .. } => {
            let _ = measure_value(value, limits)?;
            let actual = JsonPointer::get_with_limits(doc, &path_items, limits)
                .map_err(|e| wrap_path_err(e, operation, PathField::Path, op_index))?;
            let equal = json_values_equal(value, actual, true, limits, budget)?;
            if !equal {
                return Err(Error::TestFailed {
                    path: bound_token(operation.path()),
                    op_index,
                    actual_kind: value_kind(actual),
                });
            }
            Ok(current_metrics)
        }
    }
}

/// Validates that `path_items` will be a valid `add` destination after `from_items` is removed
/// from `doc`, without cloning `doc`.
fn preflight_move_destination(
    doc: &Value,
    from_items: &[String],
    path_items: &[String],
    ptr_flags: PointerFlags,
    limits: &Limits,
) -> Result<(), JsonPointerError> {
    if path_items.is_empty() {
        return Ok(());
    }
    let from_parent = &from_items[..from_items.len() - 1];
    let from_leaf = &from_items[from_items.len() - 1];
    let dest_parent_segs = &path_items[..path_items.len() - 1];
    let dest_leaf = &path_items[path_items.len() - 1];

    let dest_parent = JsonPointer::get_with_limits(doc, dest_parent_segs, limits).map_err(|_| {
        // Find the first missing intermediate segment for accurate error reporting.
        let mut cur = doc;
        for seg in dest_parent_segs {
            match cur {
                Value::Object(m) => {
                    if let Some(next) = m.get(seg) {
                        cur = next;
                    } else {
                        return JsonPointerError::NonExistentPathItem {
                            key: bound_token(seg),
                        };
                    }
                }
                Value::Array(a) => {
                    if let Some(i) = parse_canonical_array_index(seg)
                        && let Some(next) = a.get(i)
                    {
                        cur = next;
                    } else {
                        return JsonPointerError::NonExistentPathItem {
                            key: bound_token(seg),
                        };
                    }
                }
                _ => {
                    return JsonPointerError::NonExistentPathItem {
                        key: bound_token(seg),
                    };
                }
            }
        }
        JsonPointerError::NonExistentPathItem {
            key: bound_token(dest_leaf),
        }
    })?;

    match dest_parent {
        Value::Object(_) => Ok(()),
        Value::Array(arr) => {
            if dest_leaf == "-" {
                return Ok(());
            }
            let same_array = from_parent == dest_parent_segs;
            let effective_len = if same_array && parse_canonical_array_index(from_leaf).is_some() {
                arr.len().saturating_sub(1)
            } else {
                arr.len()
            };
            if effective_len == 0
                && !ptr_flags.contains(PointerFlags::STRICT_MODE)
                && parse_array_index_checked(dest_leaf).is_err()
            {
                // Empty array coercion allowed if not strict and non-numeric key
                if !dest_leaf
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_digit() || b == b'-' || b == b'+')
                {
                    return Ok(());
                }
            }
            let idx = parse_array_index_checked(dest_leaf)?;
            if idx > effective_len {
                return Err(JsonPointerError::IndexOutOfBounds {
                    index: idx,
                    len: effective_len,
                });
            }
            Ok(())
        }
        _ => Err(JsonPointerError::InvalidArrayIndex {
            key: bound_token(dest_leaf),
        }),
    }
}

/// Returns a mutable reference to an existing slot at `segments`, preserving object key order.
fn get_mut_slot<'a>(
    holder: &'a mut Value,
    segments: &[String],
    limits: &Limits,
) -> Result<&'a mut Value, JsonPointerError> {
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
        match current {
            Value::Object(map) => {
                current = map.get_mut(seg).ok_or_else(|| JsonPointerError::KeyNotFound {
                    key: bound_token(seg),
                })?;
            }
            Value::Array(arr) => {
                let idx = parse_canonical_array_index(seg).ok_or_else(|| JsonPointerError::KeyNotFound {
                    key: bound_token(seg),
                })?;
                current = arr.get_mut(idx).ok_or_else(|| JsonPointerError::KeyNotFound {
                    key: bound_token(seg),
                })?;
            }
            _ => {
                return Err(JsonPointerError::KeyNotFound {
                    key: bound_token(seg),
                });
            }
        }
    }
    Ok(current)
}
