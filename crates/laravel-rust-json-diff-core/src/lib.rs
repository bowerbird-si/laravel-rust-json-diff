// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Rust port of `swaggest/json-diff`: framework-free JSON diff, key-order rearrangement,
//! RFC 6902 JSON Patch, RFC 7396 JSON Merge Patch, RFC 6901 JSON Pointer, structural hashing,
//! and recursive value replacement.
//!
//! Upstream: <https://github.com/swaggest/json-diff>
//!
//! # Quick start
//!
//! ```
//! use laravel_rust_json_diff_core::{DiffOptions, JsonDiff, JsonMergePatch};
//! use serde_json::json;
//!
//! let original = json!({"a": 1, "b": 2});
//! let updated = json!({"b": 3, "c": 4});
//!
//! let diff = JsonDiff::new(&original, &updated, DiffOptions::NONE)?;
//! assert_eq!(diff.diff_cnt(), 3);
//!
//! let mut patched = original.clone();
//! if let Some(patch) = diff.patch() {
//!     patch.apply(&mut patched)?;
//! }
//! assert_eq!(patched, updated);
//!
//! let mut merged = original.clone();
//! if let Some(merge_patch) = diff.merge_patch() {
//!     JsonMergePatch::apply(&mut merged, merge_patch)?;
//! }
//! assert_eq!(merged, updated);
//! # Ok::<(), laravel_rust_json_diff_core::Error>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod diff;
mod error;
mod hash;
mod limits;
mod merge_patch;
mod patch;
mod pointer;
mod replace;

pub use diff::{DiffOptions, JsonDiff, ModifiedPathDiff};
pub use error::{Error, JsonPointerError, LimitError, PathField};
pub use hash::JsonHash;
pub use limits::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_DOCUMENT_BYTES, DEFAULT_MAX_NODES, DEFAULT_MAX_PATCH_OPS,
    DEFAULT_MAX_POINTER_SEGMENTS, DEFAULT_MAX_REGEX_SIZE, DEFAULT_MAX_WORK_STEPS, HARD_MAX_DEPTH, Limits,
    ValueMetrics,
};
pub use merge_patch::JsonMergePatch;
pub use patch::{JsonPatch, PatchFlags, PatchOp};
pub use pointer::{JsonPointer, PointerFlags};
pub use replace::JsonValueReplace;
