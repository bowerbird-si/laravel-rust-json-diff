// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Typed errors for JSON diff, patch, merge patch, pointer, hash, and value replacement.
//!
//! Error variants intentionally carry bounded metadata (paths, field names, operation indices,
//! and JSON value kinds) rather than raw untrusted document payloads so logging an error cannot
//! leak document contents or amplify memory.

use thiserror::Error;

/// Maximum byte length of attacker-controlled tokens retained in error strings.
pub(crate) const MAX_DIAGNOSTIC_TOKEN_BYTES: usize = 64;

/// Truncates a diagnostic token on a UTF-8 char boundary to at most `MAX_DIAGNOSTIC_TOKEN_BYTES`.
pub(crate) fn bound_token(input: &str) -> String {
    if input.len() <= MAX_DIAGNOSTIC_TOKEN_BYTES {
        return input.to_owned();
    }
    let mut end = MAX_DIAGNOSTIC_TOKEN_BYTES;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + 3);
    out.push_str(&input[..end]);
    out.push_str("...");
    out
}

/// Returns the JSON type name for a [`serde_json::Value`] without exposing its contents.
pub(crate) const fn value_kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Identifies which pointer field of a JSON Patch operation caused a [`Error::Path`] failure.
///
/// Mirrors the `$field` property of PHP `Swaggest\JsonDiff\PathException`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathField {
    /// The operation's `"path"` JSON Pointer.
    Path,
    /// The operation's `"from"` JSON Pointer (used by `copy` and `move`).
    From,
}

impl PathField {
    /// Returns the JSON Patch field name (`"path"` or `"from"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::From => "from",
        }
    }
}

impl std::fmt::Display for PathField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Resource limit violation errors for untrusted JSON documents, pointers, and patches.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum LimitError {
    /// Nesting depth exceeded [`crate::Limits::max_depth`] (or [`crate::HARD_MAX_DEPTH`]).
    #[error("maximum nesting depth exceeded (limit: {limit})")]
    DepthExceeded {
        /// The active depth limit.
        limit: usize,
    },

    /// Serialized or estimated document byte size exceeded [`crate::Limits::max_document_bytes`].
    #[error("maximum document size exceeded ({size} bytes > limit {limit} bytes)")]
    DocumentBytesExceeded {
        /// The observed or estimated byte size.
        size: usize,
        /// The configured byte limit.
        limit: usize,
    },

    /// Total JSON node count exceeded [`crate::Limits::max_nodes`].
    #[error("maximum JSON node count exceeded ({nodes} > limit {limit})")]
    NodesExceeded {
        /// The observed or projected node count.
        nodes: usize,
        /// The configured node limit.
        limit: usize,
    },

    /// JSON Patch operation count exceeded [`crate::Limits::max_patch_ops`].
    #[error("maximum patch operations exceeded ({count} > limit {limit})")]
    PatchOpsExceeded {
        /// The number of operations in the patch.
        count: usize,
        /// The configured operation limit.
        limit: usize,
    },

    /// JSON Pointer segment count exceeded [`crate::Limits::max_pointer_segments`].
    #[error("maximum pointer segments exceeded ({count} > limit {limit})")]
    PointerSegmentsExceeded {
        /// The number of segments in the pointer.
        count: usize,
        /// The configured segment limit.
        limit: usize,
    },

    /// Cumulative work steps exceeded [`crate::Limits::max_work_steps`].
    #[error("maximum work budget exceeded ({steps} steps > limit {limit})")]
    WorkBudgetExceeded {
        /// Steps charged so far.
        steps: usize,
        /// Configured work step limit.
        limit: usize,
    },

    /// Cumulative diagnostic bytes exceeded the safety cap in continue-on-error mode.
    #[error("maximum error diagnostic budget exceeded (limit: {limit} bytes)")]
    DiagnosticsBudgetExceeded {
        /// Maximum aggregate diagnostic bytes retained.
        limit: usize,
    },
}

/// Errors produced by [`crate::JsonPointer`] operations.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonPointerException`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum JsonPointerError {
    /// A non-empty pointer did not start with `/` or `#`.
    #[error("Path must start with \"/\": {path}")]
    InvalidPrefix {
        /// Bounded prefix of the malformed pointer string.
        path: String,
    },

    /// A `~` escape sequence was not `~0` or `~1` (RFC 6901 §3).
    #[error("Invalid JSON Pointer tilde escape in segment: {segment}")]
    InvalidEscape {
        /// Bounded copy of the malformed segment.
        segment: String,
    },

    /// A URI fragment pointer contained an incomplete or non-hex `%XX` escape.
    #[error("Invalid percent-encoding in URI fragment pointer segment: {segment}")]
    InvalidPercentEncoding {
        /// Bounded copy of the malformed segment.
        segment: String,
    },

    /// A URI fragment pointer percent-decoded to invalid UTF-8 bytes.
    #[error("Invalid UTF-8 sequence in URI fragment pointer segment: {segment}")]
    InvalidUtf8 {
        /// Bounded copy of the malformed segment.
        segment: String,
    },

    /// An intermediate path item did not exist and recursive key creation was disabled.
    #[error("Non-existent path item: {key}")]
    NonExistentPathItem {
        /// Bounded copy of the missing intermediate key.
        key: String,
    },

    /// A target key or index was not found during `get` or `remove`.
    #[error("Key not found: {key}")]
    KeyNotFound {
        /// Bounded copy of the missing key.
        key: String,
    },

    /// A non-integer or non-canonical key (such as leading zeros) was used on an array.
    #[error("Invalid key for array operation")]
    InvalidArrayIndex {
        /// Bounded copy of the invalid segment.
        key: String,
    },

    /// An array index exceeded the length of the target array.
    #[error("Index is greater than number of items in array")]
    IndexOutOfBounds {
        /// The requested index.
        index: usize,
        /// The current array length.
        len: usize,
    },

    /// A negative integer index was supplied for an array operation.
    #[error("Negative index")]
    NegativeIndex {
        /// Bounded copy of the negative segment.
        key: String,
    },

    /// The `-` append token appeared in a non-terminal pointer segment.
    #[error("Array append token \"-\" is only valid as the final path segment")]
    NonTerminalAppend,

    /// Attempted to remove the root document (`""`), which has no parent container.
    #[error("Cannot remove the root document")]
    CannotRemoveRoot,

    /// A `move` operation attempted to move a location into a proper child of itself (RFC 6902 §4.4).
    #[error("Cannot move a location into a proper child of itself")]
    MoveIntoSelfChild,

    /// A configured resource limit was exceeded.
    #[error(transparent)]
    LimitExceeded(#[from] LimitError),
}

/// Top-level error type for all `laravel-rust-json-diff-core` operations.
///
/// Mirrors the `Swaggest\JsonDiff\Exception` hierarchy in PHP while keeping diagnostics
/// bounded and redacting raw document payloads.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// JSON Pointer parsing or traversal error (`Swaggest\JsonDiff\JsonPointerException`).
    #[error(transparent)]
    Pointer(#[from] JsonPointerError),

    /// A required field (`op`, `path`, `value`, or `from`) was missing during patch import
    /// (`Swaggest\JsonDiff\MissingFieldException`).
    #[error("Missing \"{field}\" in operation data at index {op_index}")]
    MissingField {
        /// The missing field name.
        field: &'static str,
        /// Zero-based index of the invalid operation in the patch array.
        op_index: usize,
    },

    /// A patch operation field had an unexpected JSON type
    /// (`Swaggest\JsonDiff\InvalidFieldTypeException`).
    #[error("Invalid field type - \"{field}\" should be of type: {expected_type} (at index {op_index})")]
    InvalidFieldType {
        /// The field name.
        field: &'static str,
        /// The expected type name (for example `"string"`).
        expected_type: &'static str,
        /// Zero-based index of the invalid operation in the patch array.
        op_index: usize,
    },

    /// An unsupported `"op"` value was encountered during patch import
    /// (`Swaggest\JsonDiff\UnknownOperationException`).
    #[error("Unknown \"op\": {op} (at index {op_index})")]
    UnknownOperation {
        /// Bounded copy of the unrecognized operation name.
        op: String,
        /// Zero-based index of the invalid operation in the patch array.
        op_index: usize,
    },

    /// A patch input was not an array or an operation element was not a JSON object.
    #[error("{message}")]
    InvalidOperation {
        /// Human-readable error message.
        message: &'static str,
        /// Zero-based operation index when the failure occurred on an array element.
        op_index: Option<usize>,
    },

    /// A JSON Patch `test` operation failed (`Swaggest\JsonDiff\PatchTestOperationFailedException`).
    ///
    /// Raw document values are redacted so logging this error cannot expose sensitive data.
    #[error("Test operation failed at path \"{path}\" (op index {op_index}, actual type: {actual_kind})")]
    TestFailed {
        /// Bounded target JSON Pointer path of the failing `test` operation.
        path: String,
        /// Zero-based index of the failing operation within the patch.
        op_index: usize,
        /// JSON type name (`"null"`, `"boolean"`, `"number"`, `"string"`, `"array"`, `"object"`)
        /// of the actual value found at `path`.
        actual_kind: &'static str,
    },

    /// A JSON Pointer error occurred while applying a specific patch operation
    /// (`Swaggest\JsonDiff\PathException`).
    #[error("{message}")]
    Path {
        /// Underlying pointer error message.
        message: String,
        /// The underlying pointer error.
        #[source]
        source: Box<JsonPointerError>,
        /// Operation name (`"add"`, `"remove"`, `"replace"`, `"move"`, `"copy"`, or `"test"`).
        op: &'static str,
        /// Bounded pointer string from the failing field.
        path: String,
        /// Whether the error occurred on `"path"` or `"from"`.
        field: PathField,
        /// Zero-based index of the failing operation within the patch.
        op_index: usize,
    },

    /// A diff cannot be represented losslessly as an RFC 7396 JSON Merge Patch (for example,
    /// adding a new object member whose value is `null`, since RFC 7396 interprets `null` as
    /// member deletion).
    #[error("RFC 7396 JSON Merge Patch cannot represent a new null object member at \"{path}\"")]
    UnrepresentableMergePatch {
        /// Bounded JSON Pointer path of the unrepresentable member.
        path: String,
    },

    /// An invalid or oversized regular expression was passed to [`crate::JsonValueReplace`].
    #[error("Invalid path filter regex: {message}")]
    InvalidRegex {
        /// Bounded summary of the regex compilation error.
        message: String,
    },

    /// A configured resource limit was exceeded.
    #[error(transparent)]
    LimitExceeded(#[from] LimitError),

    /// JSON text could not be parsed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
