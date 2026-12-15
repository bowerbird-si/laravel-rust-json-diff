// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Typed errors for JSON diff, patch, merge patch, pointer, hash, and value replacement.

use crate::patch::PatchOp;
use serde_json::Value;
use thiserror::Error;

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
    /// Nesting depth exceeded [`crate::Limits::max_depth`].
    #[error("maximum nesting depth exceeded (limit: {limit})")]
    DepthExceeded {
        /// The configured depth limit.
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
        /// The malformed pointer string.
        path: String,
    },

    /// An intermediate path item did not exist and recursive key creation was disabled.
    #[error("Non-existent path item: {key}")]
    NonExistentPathItem {
        /// The missing intermediate key.
        key: String,
    },

    /// A target key or index was not found during `get` or `remove`.
    #[error("Key not found: {key}")]
    KeyNotFound {
        /// The missing key.
        key: String,
    },

    /// A non-integer or non-canonical key (such as leading zeros) was used on an array.
    #[error("Invalid key for array operation")]
    InvalidArrayIndex {
        /// The invalid segment.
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
        /// The negative segment.
        key: String,
    },

    /// A `move` operation attempted to move a location into a proper child of itself (RFC 6902 §4.4).
    #[error("Cannot move a location into a proper child of itself")]
    MoveIntoSelfChild,

    /// A configured resource limit was exceeded.
    #[error(transparent)]
    LimitExceeded(#[from] LimitError),
}

/// Top-level error type for all `laravel-rust-json-diff-core` operations.
///
/// Mirrors the `Swaggest\JsonDiff\Exception` hierarchy in PHP.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// JSON Pointer parsing or traversal error (`Swaggest\JsonDiff\JsonPointerException`).
    #[error(transparent)]
    Pointer(#[from] JsonPointerError),

    /// A required field (`op`, `path`, `value`, or `from`) was missing during patch import
    /// (`Swaggest\JsonDiff\MissingFieldException`).
    #[error("Missing \"{field}\" in operation data")]
    MissingField {
        /// The missing field name.
        field: String,
        /// The raw operation value.
        operation: Box<Value>,
    },

    /// A patch operation field had an unexpected JSON type
    /// (`Swaggest\JsonDiff\InvalidFieldTypeException`).
    #[error("Invalid field type - \"{field}\" should be of type: {expected_type}")]
    InvalidFieldType {
        /// The field name.
        field: String,
        /// The expected type name (for example `"string"`).
        expected_type: String,
        /// The raw operation value.
        operation: Box<Value>,
    },

    /// An unsupported `"op"` value was encountered during patch import
    /// (`Swaggest\JsonDiff\UnknownOperationException`).
    #[error("Unknown \"op\": {op}")]
    UnknownOperation {
        /// The unrecognized operation name.
        op: String,
        /// The raw operation value.
        operation: Box<Value>,
    },

    /// A patch input was not an array or an operation element was not a JSON object.
    #[error("{message}")]
    InvalidOperation {
        /// Human-readable error message.
        message: String,
        /// The offending JSON value.
        operation: Box<Value>,
    },

    /// A JSON Patch `test` operation failed (`Swaggest\JsonDiff\PatchTestOperationFailedException`).
    #[error("Test operation failed at path \"{}\"", operation.path())]
    TestFailed {
        /// The failing `test` operation.
        operation: Box<PatchOp>,
        /// The actual value found in the document.
        actual: Box<Value>,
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
        /// The failing patch operation.
        operation: Box<PatchOp>,
        /// Whether the error occurred on `"path"` or `"from"`.
        field: PathField,
        /// Zero-based index of the failing operation within the patch.
        op_index: usize,
    },

    /// An invalid or oversized regular expression was passed to [`crate::JsonValueReplace`].
    #[error("Invalid path filter regex: {message}")]
    InvalidRegex {
        /// Details from the regex compiler.
        message: String,
    },

    /// A configured resource limit was exceeded.
    #[error(transparent)]
    LimitExceeded(#[from] LimitError),

    /// JSON text could not be parsed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
