# Getting started

Install `laravel-rust-json-diff` in a Laravel for Rust application or depend directly on `laravel-rust-json-diff-core` in any Rust project.

## Prerequisites

- Rust 1.99 or newer (edition 2024).
- `laravel-rust` 0.3 when using the Laravel service provider and configuration adapter.

## Installation

Add the adapter crate to your `Cargo.toml`:

```toml
[dependencies]
laravel-rust-json-diff = { git = "https://github.com/bowerbird-si/laravel-rust-json-diff" }
serde_json = { version = "1", features = ["preserve_order"] }
```

If you do not need Laravel integration, depend on the framework-free core crate instead:

```toml
[dependencies]
laravel-rust-json-diff-core = { git = "https://github.com/bowerbird-si/laravel-rust-json-diff" }
serde_json = { version = "1", features = ["preserve_order"] }
```

## Minimal example

This program computes a diff with array rearrangement, applies the generated RFC 6902 JSON Patch atomically, and applies the generated RFC 7396 JSON Merge Patch:

```rust
use laravel_rust_json_diff::{DiffOptions, Error, JsonDiff, JsonMergePatch};
use serde_json::json;

fn main() -> Result<(), Error> {
    let original = json!({
        "name": "order-100",
        "items": [
            {"sku": "A1", "qty": 2},
            {"sku": "B2", "qty": 1}
        ],
        "draft": true
    });

    let updated = json!({
        "currency": "EUR",
        "items": [
            {"sku": "B2", "qty": 3},
            {"sku": "A1", "qty": 2}
        ],
        "name": "order-100"
    });

    let diff = JsonDiff::new(&original, &updated, DiffOptions::REARRANGE_ARRAYS)?;
    assert_eq!(diff.diff_cnt(), 3);

    let mut patched = original.clone();
    if let Some(patch) = diff.patch() {
        patch.apply(&mut patched)?;
    }
    assert_eq!(&patched, diff.rearranged());

    let mut merged = original.clone();
    if let Some(merge_patch) = diff.merge_patch() {
        JsonMergePatch::apply(&mut merged, merge_patch)?;
    }
    assert_eq!(&merged, diff.rearranged());
    Ok(())
}
```

## Laravel for Rust setup

Register `JsonDiffServiceProvider` on your `Application` builder to load `JSON_DIFF_*` environment variables into `JsonDiffConfig` and bind `JsonDiffService` as a singleton:

```rust
use laravel::Application;
use laravel_rust_json_diff::{JsonDiffService, JsonDiffServiceProvider};
use serde_json::json;

async fn diff_via_service() -> laravel::Result<usize> {
    let app = Application::configure()
        .with_env("APP_ENV", "testing")
        .with_env("JSON_DIFF_REARRANGE_ARRAYS", "true")
        .with_providers(|providers| {
            providers.add(JsonDiffServiceProvider::new());
        })
        .create();
    app.boot().await?;

    let service = app.resolve::<JsonDiffService>().await;
    let diff = service
        .diff(&json!({"a": 1}), &json!({"a": 2}))
        .map_err(|err| laravel::abort_with(422, err.to_string()))?;
    Ok(diff.diff_cnt())
}
```

At boot, `JsonDiffServiceProvider` calls `JsonDiffConfig::validate()` and fails closed with an HTTP 500 error if any configured resource limit is zero.

## Next

- [Configuration](configuration.md) for all `JSON_DIFF_*` environment variables, option flags, and `Limits`.
- [Cookbook](cookbook.md) for complete recipes covering untrusted patches, merge patches, pointers, and value replacement.
- [Security](security.md) for trust boundaries and protection against amplification attacks.
