//! Rust port of `swaggest/json-diff`: JSON diff, key-order rearrangement, RFC 6902 JSON Patch,
//! RFC 7396 JSON Merge Patch, and RFC 6901 JSON Pointer for Laravel for Rust.
//!
//! Upstream: <https://github.com/swaggest/json-diff>
//!
//! ```
//! assert_eq!(laravel_rust_json_diff::version(), env!("CARGO_PKG_VERSION"));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod config;
mod provider;
mod service;

pub use config::{ConfigError, JsonDiffConfig};
pub use laravel_rust_json_diff_core::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_DOCUMENT_BYTES, DEFAULT_MAX_NODES, DEFAULT_MAX_PATCH_OPS,
    DEFAULT_MAX_POINTER_SEGMENTS, DEFAULT_MAX_REGEX_SIZE, DEFAULT_MAX_WORK_STEPS, DiffOptions, Error,
    HARD_MAX_DEPTH, JsonDiff, JsonHash, JsonMergePatch, JsonPatch, JsonPointer, JsonPointerError,
    JsonValueReplace, LimitError, Limits, ModifiedPathDiff, PatchFlags, PatchOp, PathField, PointerFlags,
    ValueMetrics,
};
pub use provider::JsonDiffServiceProvider;
pub use service::JsonDiffService;

/// Returns the version of this crate.
///
/// ```
/// assert!(!laravel_rust_json_diff::version().is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
