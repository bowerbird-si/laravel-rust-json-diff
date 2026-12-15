//! Rust port of swaggest/json-diff: JSON diff, rearrange, RFC 6902 patch, RFC 7396 merge patch, and RFC 6901 pointer.
//!
//! Upstream: <https://github.com/swaggest/json-diff>
//!
//! ```
//! assert_eq!(laravel_rust_json_diff::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_json_diff::version().is_empty());
/// ```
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
