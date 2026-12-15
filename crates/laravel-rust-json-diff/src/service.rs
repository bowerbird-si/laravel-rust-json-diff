//! Laravel singleton service wrapping `laravel-rust-json-diff-core` with configured limits.

use crate::config::{ConfigError, JsonDiffConfig};
use laravel_rust_json_diff_core::{
    DiffOptions, Error, JsonDiff, JsonHash, JsonMergePatch, JsonPatch, JsonPointer, JsonValueReplace, Limits,
};
use serde_json::Value;
use std::sync::Arc;

/// Application singleton service for bounded JSON diff, patch, merge patch, and pointer work.
///
/// Registered by [`crate::JsonDiffServiceProvider`] using [`JsonDiffConfig`].
///
/// ```
/// use laravel_rust_json_diff::{JsonDiffConfig, JsonDiffService};
/// use serde_json::json;
///
/// let service = JsonDiffService::new(JsonDiffConfig::default());
/// let diff = service.diff(&json!({"a": 1}), &json!({"a": 2}))?;
/// assert_eq!(diff.diff_cnt(), 1);
/// # Ok::<(), laravel_rust_json_diff::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct JsonDiffService {
    config: Arc<JsonDiffConfig>,
}

impl JsonDiffService {
    /// Creates a new service from `config`.
    #[must_use]
    pub fn new(config: JsonDiffConfig) -> Self {
        Self {
            config: Arc::new(config),
        }
    }

    /// Validates `config` and creates a new service, returning [`ConfigError`] if any resource
    /// limit is zero.
    pub fn try_new(config: JsonDiffConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self::new(config))
    }

    /// Returns the active [`JsonDiffConfig`].
    #[must_use]
    pub fn config(&self) -> &JsonDiffConfig {
        &self.config
    }

    /// Returns the active resource [`Limits`].
    #[must_use]
    pub fn limits(&self) -> Limits {
        self.config.limits()
    }

    /// Parses untrusted JSON text using this service's [`Limits`].
    pub fn parse_json_str(&self, input: &str) -> Result<Value, Error> {
        self.limits().parse_json_str(input)
    }

    /// Compares `original` and `new` using the service's default options and [`Limits`].
    ///
    /// Mirrors `new JsonDiff($original, $new, $options)`.
    pub fn diff(&self, original: &Value, new: &Value) -> Result<JsonDiff, Error> {
        JsonDiff::with_limits::<&str>(original, new, self.config.default_options(), &[], &self.limits())
    }

    /// Compares `original` and `new` with explicit `options` and `skip_paths`, enforcing the
    /// service's [`Limits`].
    pub fn diff_with_options<S: AsRef<str>>(
        &self,
        original: &Value,
        new: &Value,
        options: DiffOptions,
        skip_paths: &[S],
    ) -> Result<JsonDiff, Error> {
        JsonDiff::with_limits(original, new, options, skip_paths, &self.limits())
    }

    /// Imports an RFC 6902 [`JsonPatch`] from a [`Value`] using the service's [`Limits`] and
    /// default [`crate::PatchFlags`].
    pub fn import_patch(&self, data: &Value) -> Result<JsonPatch, Error> {
        let mut patch = JsonPatch::import_with_limits(data, &self.limits())?;
        patch.set_flags(self.config.default_patch_flags());
        Ok(patch)
    }

    /// Parses and imports an RFC 6902 [`JsonPatch`] from JSON text using the service's [`Limits`]
    /// and default [`crate::PatchFlags`].
    pub fn parse_patch_str(&self, json: &str) -> Result<JsonPatch, Error> {
        let mut patch = JsonPatch::from_json_str_with_limits(json, &self.limits())?;
        patch.set_flags(self.config.default_patch_flags());
        Ok(patch)
    }

    /// Applies an RFC 6902 [`JsonPatch`] atomically to `doc` under the service's [`Limits`].
    pub fn apply_patch(&self, doc: &mut Value, patch: &JsonPatch) -> Result<(), Error> {
        patch.apply_with_limits(doc, &self.limits())
    }

    /// Applies an RFC 7396 JSON Merge Patch to `target` under the service's [`Limits`].
    pub fn apply_merge_patch(&self, target: &mut Value, patch: &Value) -> Result<(), Error> {
        JsonMergePatch::apply_with_limits(target, patch, &self.limits())
    }

    /// Computes an RFC 7396 JSON Merge Patch from `original` to `new` under the service's
    /// [`Limits`].
    pub fn merge_patch_diff(&self, original: &Value, new: &Value) -> Result<Value, Error> {
        JsonMergePatch::diff_with_limits(original, new, &self.limits())
    }

    /// Reads a value by RFC 6901 JSON Pointer under the service's [`Limits`].
    pub fn get_pointer<'a>(&self, doc: &'a Value, pointer: &str) -> Result<&'a Value, Error> {
        Ok(JsonPointer::get_by_pointer_with_limits(
            doc,
            pointer,
            &self.limits(),
        )?)
    }

    /// Computes the non-cryptographic structural XOR hash of `data` using the service's default
    /// options and [`Limits`].
    pub fn hash(&self, data: &Value) -> Result<Vec<u8>, Error> {
        let hasher = JsonHash::with_limits(self.config.default_options(), self.limits());
        hasher.xor_hash(data, "")
    }

    /// Constructs a [`JsonValueReplace`] configured with the service's [`Limits`] and optional
    /// Rust regex `path_filter`.
    pub fn value_replace(
        &self,
        search: Value,
        replace: Value,
        path_filter: Option<&str>,
    ) -> Result<JsonValueReplace, Error> {
        match path_filter {
            Some(pattern) => {
                JsonValueReplace::with_path_filter_and_limits(search, replace, pattern, self.limits())
            }
            None => Ok(JsonValueReplace::with_limits(search, replace, self.limits())),
        }
    }
}
