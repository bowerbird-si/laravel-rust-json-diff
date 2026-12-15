//! Application configuration section for `laravel-rust-json-diff`.

use laravel::config::Section;
use laravel_rust_json_diff_core::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_DOCUMENT_BYTES, DEFAULT_MAX_NODES, DEFAULT_MAX_PATCH_OPS,
    DEFAULT_MAX_POINTER_SEGMENTS, DEFAULT_MAX_REGEX_SIZE, DEFAULT_MAX_WORK_STEPS, DiffOptions, Limits,
    PatchFlags,
};
use thiserror::Error;

/// Invalid configuration error for [`JsonDiffConfig`].
///
/// ```
/// use laravel_rust_json_diff::{ConfigError, JsonDiffConfig};
///
/// let mut config = JsonDiffConfig::default();
/// config.max_depth = 0;
/// assert!(matches!(
///     config.validate(),
///     Err(ConfigError::ZeroLimit("JSON_DIFF_MAX_DEPTH"))
/// ));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// A resource limit was configured as zero.
    #[error("{0} must be greater than zero")]
    ZeroLimit(&'static str),
}

/// Laravel configuration section for [`crate::JsonDiffService`].
///
/// Environment variables use the `JSON_DIFF_*` prefix. Defaults match
/// `swaggest/json-diff` (`DiffOptions::NONE`, `PatchFlags::NONE`) with safe
/// [`Limits::default`] resource bounds.
///
/// ```
/// use laravel_rust_json_diff::JsonDiffConfig;
///
/// let config = JsonDiffConfig::default();
/// assert!(!config.rearrange_arrays);
/// assert!(config.validate().is_ok());
/// ```
#[derive(Debug, Clone, Section)]
#[non_exhaustive]
pub struct JsonDiffConfig {
    /// Enable `JsonDiff::REARRANGE_ARRAYS` by default.
    #[env("JSON_DIFF_REARRANGE_ARRAYS", default = false)]
    pub rearrange_arrays: bool,

    /// Enable `JsonDiff::JSON_URI_FRAGMENT_ID` (`#/...`) paths by default.
    #[env("JSON_DIFF_URI_FRAGMENT_ID", default = false)]
    pub uri_fragment_id: bool,

    /// Enable `JsonDiff::SKIP_TEST_OPS` by default when generating RFC 6902 patches.
    #[env("JSON_DIFF_SKIP_TEST_OPS", default = false)]
    pub skip_test_ops: bool,

    /// Enable `JsonDiff::COLLECT_MODIFIED_DIFF` by default.
    #[env("JSON_DIFF_COLLECT_MODIFIED_DIFF", default = false)]
    pub collect_modified_diff: bool,

    /// Enable `JsonPatch::STRICT_MODE` by default (disallow empty array to object coercion).
    #[env("JSON_DIFF_STRICT_PATCH_MODE", default = false)]
    pub strict_patch_mode: bool,

    /// Maximum JSON nesting depth.
    #[env("JSON_DIFF_MAX_DEPTH", default = DEFAULT_MAX_DEPTH)]
    pub max_depth: usize,

    /// Maximum JSON document byte size (input text and estimated output size).
    #[env("JSON_DIFF_MAX_DOCUMENT_BYTES", default = DEFAULT_MAX_DOCUMENT_BYTES)]
    pub max_document_bytes: usize,

    /// Maximum total JSON nodes per document.
    #[env("JSON_DIFF_MAX_NODES", default = DEFAULT_MAX_NODES)]
    pub max_nodes: usize,

    /// Maximum operations per RFC 6902 JSON Patch.
    #[env("JSON_DIFF_MAX_PATCH_OPS", default = DEFAULT_MAX_PATCH_OPS)]
    pub max_patch_ops: usize,

    /// Maximum segments per RFC 6901 JSON Pointer.
    #[env("JSON_DIFF_MAX_POINTER_SEGMENTS", default = DEFAULT_MAX_POINTER_SEGMENTS)]
    pub max_pointer_segments: usize,

    /// Maximum compiled size (bytes) for [`crate::JsonValueReplace`] path filter regexes.
    #[env("JSON_DIFF_MAX_REGEX_SIZE", default = DEFAULT_MAX_REGEX_SIZE)]
    pub max_regex_size: usize,

    /// Maximum cumulative work steps charged per top-level operation.
    #[env("JSON_DIFF_MAX_WORK_STEPS", default = DEFAULT_MAX_WORK_STEPS)]
    pub max_work_steps: usize,
}

impl JsonDiffConfig {
    /// Validates that every configured resource limit is non-zero.
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (name, value) in [
            ("JSON_DIFF_MAX_DEPTH", self.max_depth),
            ("JSON_DIFF_MAX_DOCUMENT_BYTES", self.max_document_bytes),
            ("JSON_DIFF_MAX_NODES", self.max_nodes),
            ("JSON_DIFF_MAX_PATCH_OPS", self.max_patch_ops),
            ("JSON_DIFF_MAX_POINTER_SEGMENTS", self.max_pointer_segments),
            ("JSON_DIFF_MAX_REGEX_SIZE", self.max_regex_size),
            ("JSON_DIFF_MAX_WORK_STEPS", self.max_work_steps),
        ] {
            if value == 0 {
                return Err(ConfigError::ZeroLimit(name));
            }
        }
        Ok(())
    }

    /// Builds a [`Limits`] instance from this configuration.
    #[must_use]
    pub const fn limits(&self) -> Limits {
        Limits::new()
            .with_max_depth(self.max_depth)
            .with_max_document_bytes(self.max_document_bytes)
            .with_max_nodes(self.max_nodes)
            .with_max_patch_ops(self.max_patch_ops)
            .with_max_pointer_segments(self.max_pointer_segments)
            .with_max_regex_size(self.max_regex_size)
            .with_max_work_steps(self.max_work_steps)
    }

    /// Builds the default [`DiffOptions`] enabled by this configuration.
    #[must_use]
    pub const fn default_options(&self) -> DiffOptions {
        let mut opts = DiffOptions::NONE;
        if self.rearrange_arrays {
            opts = opts.union(DiffOptions::REARRANGE_ARRAYS);
        }
        if self.uri_fragment_id {
            opts = opts.union(DiffOptions::JSON_URI_FRAGMENT_ID);
        }
        if self.skip_test_ops {
            opts = opts.union(DiffOptions::SKIP_TEST_OPS);
        }
        if self.collect_modified_diff {
            opts = opts.union(DiffOptions::COLLECT_MODIFIED_DIFF);
        }
        opts
    }

    /// Builds the default [`PatchFlags`] enabled by this configuration.
    #[must_use]
    pub const fn default_patch_flags(&self) -> PatchFlags {
        if self.strict_patch_mode {
            PatchFlags::STRICT_MODE
        } else {
            PatchFlags::NONE
        }
    }
}
