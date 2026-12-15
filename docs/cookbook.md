# Cookbook

End-to-end recipes for diffing API schemas, applying untrusted RFC 6902 and RFC 7396 patches, querying with JSON Pointer, and replacing matching subtrees.

## 1. Detect breaking changes and inspect modified paths

**Goal:** Compare two versions of a JSON API specification, ignore volatile metadata paths, rearrange object arrays by their unique key, and inspect removals and modifications.

**Setup:** Depends on `laravel-rust-json-diff` (or `laravel-rust-json-diff-core`) and `serde_json`.

**Complete code:**

```rust
use laravel_rust_json_diff::{DiffOptions, Error, JsonDiff};
use serde_json::json;

fn review_spec_changes() -> Result<(), Error> {
    let v1 = json!({
        "generated_at": "2026-12-01T00:00:00Z",
        "parameters": [
            {"name": "limit", "in": "query", "required": false},
            {"name": "cursor", "in": "query", "required": false}
        ],
        "deprecated_flag": true
    });

    let v2 = json!({
        "generated_at": "2026-12-15T00:00:00Z",
        "parameters": [
            {"name": "cursor", "in": "query", "required": true},
            {"name": "limit", "in": "query", "required": false}
        ]
    });

    let diff = JsonDiff::with_skip_paths(
        &v1,
        &v2,
        DiffOptions::REARRANGE_ARRAYS | DiffOptions::COLLECT_MODIFIED_DIFF,
        &["/generated_at"],
    )?;

    assert_eq!(diff.removed_paths(), ["/deprecated_flag"]);
    assert_eq!(diff.modified_paths(), ["/parameters/1/required"]);
    assert_eq!(diff.modified_diff().len(), 1);
    assert_eq!(diff.modified_diff()[0].original, json!(false));
    assert_eq!(diff.modified_diff()[0].new, json!(true));
    Ok(())
}
```

**How it works and pitfalls:** `REARRANGE_ARRAYS` identifies `"name"` as a unique field across every item in `parameters`, aligning `"cursor"` back to index `1` so only `/parameters/1/required` is reported as changed. Note that `skip_paths` matches scalar/leaf modifications (matching PHP `swaggest/json-diff`); it does not skip object key additions or removals.

## 2. Apply untrusted RFC 6902 JSON Patch requests atomically

**Goal:** Parse an incoming `application/json-patch+json` request body under strict resource bounds and apply it atomically so a failed `test` or missing path never leaves partial writes.

**Setup:** Register `JsonDiffServiceProvider` on your `Application` (or instantiate `JsonDiffService::new(JsonDiffConfig::default())`).

**Complete code:**

```rust
use laravel_rust_json_diff::{Error, JsonDiffConfig, JsonDiffService};
use serde_json::{Value, json};

fn handle_patch_request(current: &mut Value, raw_patch: &str) -> Result<(), Error> {
    let mut config = JsonDiffConfig::default();
    config.strict_patch_mode = true;
    config.max_patch_ops = 50;
    config.max_nodes = 2_000;
    let service = JsonDiffService::new(config);

    let patch = service.parse_patch_str(raw_patch)?;
    service.apply_patch(current, &patch)
}

fn run_atomic_patch_example() {
    let mut doc = json!({"version": 1, "title": "Draft"});
    let failing_patch = r#"[
        {"op": "replace", "path": "/title", "value": "Published"},
        {"op": "test", "path": "/version", "value": 2}
    ]"#;

    let err = handle_patch_request(&mut doc, failing_patch).unwrap_err();
    assert!(matches!(err, Error::TestFailed { .. }));
    assert_eq!(doc["title"], json!("Draft"));
}
```

**How it works and pitfalls:** `apply_patch` validates depth, node count, and estimated byte size before every `add` or `copy` (blocking exponential `copy` amplification) and commits changes only when all operations succeed. If you pass client-supplied patches, validate allowed paths or deserialize the resulting JSON into an allowlisted DTO before saving to your database.

## 3. Generate and apply RFC 7396 JSON Merge Patches

**Goal:** Compute a compact RFC 7396 merge patch between two JSON states and apply it to update a stored document, deleting members mapped to `null`.

**Setup:** Depends on `laravel-rust-json-diff` (or `laravel-rust-json-diff-core`).

**Complete code:**

```rust
use laravel_rust_json_diff::{Error, JsonMergePatch};
use serde_json::json;

fn merge_patch_workflow() -> Result<(), Error> {
    let original = json!({
        "title": "Goodbye!",
        "author": {"givenName": "Jane", "familyName": "Placeholder"},
        "tags": ["example", "sample"]
    });
    let desired = json!({
        "title": "Hello!",
        "author": {"givenName": "Jane"},
        "tags": ["example"]
    });

    let merge_patch = JsonMergePatch::diff(&original, &desired)?;
    assert_eq!(merge_patch["author"]["familyName"], json!(null));

    let mut target = original.clone();
    JsonMergePatch::apply(&mut target, &merge_patch)?;
    assert_eq!(target, desired);
    Ok(())
}
```

**How it works and pitfalls:** Per RFC 7396, JSON Merge Patch replaces arrays wholesale and treats `null` as key deletion, so it cannot set an object member to a literal `null` value. Use RFC 6902 `JsonPatch` when you need explicit `null` values or fine-grained array edits.

## 4. Navigate and mutate documents with RFC 6901 JSON Pointer

**Goal:** Escape keys containing `/` and `~`, parse both JSON string (`/a~1b`) and URI fragment (`#/c%25d`) pointers, and perform bounded `get`, `add`, and `remove` calls.

**Setup:** Depends on `laravel-rust-json-diff` (or `laravel-rust-json-diff-core`).

**Complete code:**

```rust
use laravel_rust_json_diff::{JsonPointer, JsonPointerError, PointerFlags};
use serde_json::json;

fn pointer_workflow() -> Result<(), JsonPointerError> {
    let mut doc = json!({"a/b": 1, "c%d": ["first", "second"]});

    let escaped = JsonPointer::build_path(&["a/b"], false);
    assert_eq!(escaped, "/a~1b");
    assert_eq!(JsonPointer::get_by_pointer(&doc, &escaped)?, &json!(1));
    assert_eq!(JsonPointer::get_by_pointer(&doc, "#/c%25d/1")?, &json!("second"));

    let segs = JsonPointer::split_path("/nested/deep/value")?;
    JsonPointer::add(&mut doc, &segs, json!(42), PointerFlags::RECURSIVE_KEY_CREATION)?;
    assert_eq!(JsonPointer::get(&doc, &segs)?, &json!(42));

    let removed = JsonPointer::remove(&mut doc, &JsonPointer::split_path("/c%d/0")?, PointerFlags::NONE)?;
    assert_eq!(removed, json!("first"));
    assert_eq!(doc["c%d"], json!(["second"]));
    Ok(())
}
```

**How it works and pitfalls:** RFC 6901 array indices reject leading zeros (`01`), signs (`+1`, `-1`), and non-canonical numbers (`1e0`). `JsonPointer::add` with `PointerFlags::RECURSIVE_KEY_CREATION` turns a missing parent into an array when the next segment is `"0"` and into an object otherwise, matching PHP `swaggest/json-diff`.

## 5. Recursively replace matching JSON values with a path filter

**Goal:** Find every JSON node structurally equal to a target value under paths matching a regular expression, replace it, and record all modified paths.

**Setup:** Depends on `laravel-rust-json-diff` (or `laravel-rust-json-diff-core`).

**Complete code:**

```rust
use laravel_rust_json_diff::{Error, JsonValueReplace};
use serde_json::json;

fn replace_matching_nodes() -> Result<(), Error> {
    let data = json!({
        "data": [
            {"a": "b", "c": "d"},
            {"c": "d", "a": "b"},
            {"c": "d"}
        ],
        "o": {"a": "b", "c": "d"}
    });

    let mut replacer = JsonValueReplace::with_path_filter(
        json!({"a": "b", "c": "d"}),
        json!({"a": "b", "c": "d", "e": "f"}),
        ".*/data/.*",
    )?;

    let updated = replacer.process(&data)?;
    assert_eq!(replacer.affected_paths(), ["/data/0", "/data/1"]);
    assert_eq!(updated["o"], json!({"a": "b", "c": "d"}));
    assert_eq!(updated["data"][0]["e"], json!("f"));
    Ok(())
}
```

**How it works and pitfalls:** Object equality ignores key order (`{"c": "d", "a": "b"}` matches `{"a": "b", "c": "d"}`). Unlike PHP's `preg_match`, pass a plain Rust regular expression without PCRE delimiters (`".*/data/.*"`, not `"~.*/data/.*~"`).
