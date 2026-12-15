# Configuration

Configure default diff options, strict patch behaviour, and untrusted-input resource budgets via `JsonDiffConfig`, `Limits`, `DiffOptions`, `PatchFlags`, and `PointerFlags`.

## Environment variables

`JsonDiffServiceProvider` discovers `JsonDiffConfig` from `JSON_DIFF_*` environment variables. Every numeric limit must be greater than zero; zero values fail application boot (and `JsonDiffService::try_new`) with `ConfigError::ZeroLimit`. `max_depth` is additionally clamped to `HARD_MAX_DEPTH` (`256`).

| Variable | Field | Default | Effect |
| --- | --- | --- | --- |
| `JSON_DIFF_REARRANGE_ARRAYS` | `rearrange_arrays` | `false` | Enables `DiffOptions::REARRANGE_ARRAYS` on `JsonDiffService::diff`. |
| `JSON_DIFF_URI_FRAGMENT_ID` | `uri_fragment_id` | `false` | Uses `#/...` URI fragment JSON Pointer paths by default. |
| `JSON_DIFF_SKIP_TEST_OPS` | `skip_test_ops` | `false` | Omits RFC 6902 `test` ops before `replace` ops in generated patches. |
| `JSON_DIFF_COLLECT_MODIFIED_DIFF` | `collect_modified_diff` | `false` | Populates `JsonDiff::modified_diff()` by default. |
| `JSON_DIFF_STRICT_PATCH_MODE` | `strict_patch_mode` | `false` | Sets `PatchFlags::STRICT_MODE` on imported patches. |
| `JSON_DIFF_MAX_DEPTH` | `max_depth` | `64` | Maximum nesting depth for values, pointers, diffs, patches, and hashes (clamped at `256`). |
| `JSON_DIFF_MAX_DOCUMENT_BYTES` | `max_document_bytes` | `4194304` (4 MiB) | Maximum raw JSON byte length and compact-escaped output/retained byte budget. |
| `JSON_DIFF_MAX_NODES` | `max_nodes` | `100000` | Maximum total JSON nodes per input or output document. |
| `JSON_DIFF_MAX_PATCH_OPS` | `max_patch_ops` | `10000` | Maximum operations in an imported, applied, or generated RFC 6902 patch. |
| `JSON_DIFF_MAX_POINTER_SEGMENTS` | `max_pointer_segments` | `64` | Maximum segments in a JSON Pointer. |
| `JSON_DIFF_MAX_REGEX_SIZE` | `max_regex_size` | `65536` (64 KiB) | Cap in bytes on both raw pattern text and compiled size for `JsonValueReplace` path regexes. |
| `JSON_DIFF_MAX_WORK_STEPS` | `max_work_steps` | `1000000` | Cumulative per-call work budget across diff, hash, patch, merge, and replace operations. |

## Core `Limits` builder

When calling `laravel-rust-json-diff-core` directly, construct a custom `Limits` value and pass it to the `*_with_limits` methods:

```rust
use laravel_rust_json_diff_core::{Error, JsonPatch, Limits};
use serde_json::json;

fn apply_bounded_patch(raw_patch: &str) -> Result<serde_json::Value, Error> {
    let limits = Limits::default()
        .with_max_depth(32)
        .with_max_document_bytes(256 * 1024)
        .with_max_nodes(5_000)
        .with_max_patch_ops(100)
        .with_max_pointer_segments(32)
        .with_max_work_steps(200_000);

    let patch = JsonPatch::from_json_str_with_limits(raw_patch, &limits)?;
    let mut doc = json!({"status": "draft", "tags": ["v1"]});
    patch.apply_with_limits(&mut doc, &limits)?;
    Ok(doc)
}
```

## `DiffOptions` flags

Combine flags with `|` (bitwise OR):

| Flag | PHP constant | Behaviour |
| --- | --- | --- |
| `DiffOptions::REARRANGE_ARRAYS` | `JsonDiff::REARRANGE_ARRAYS` | Aligns array items by unique object field or `JsonHash` equality before diffing. |
| `DiffOptions::STOP_ON_DIFF` | `JsonDiff::STOP_ON_DIFF` | Stops traversal at the first detected difference (`diff_cnt() == 1`). |
| `DiffOptions::JSON_URI_FRAGMENT_ID` | `JsonDiff::JSON_URI_FRAGMENT_ID` | Formats pointers as URI fragments (`#/c%25d`) instead of JSON strings (`/c%d`). |
| `DiffOptions::SKIP_JSON_PATCH` | `JsonDiff::SKIP_JSON_PATCH` | Skips building the RFC 6902 patch (`diff.patch()` returns `None`). |
| `DiffOptions::SKIP_JSON_MERGE_PATCH` | `JsonDiff::SKIP_JSON_MERGE_PATCH` | Skips building the RFC 7396 merge patch (`diff.merge_patch()` returns `None`). |
| `DiffOptions::COLLECT_MODIFIED_DIFF` | `JsonDiff::COLLECT_MODIFIED_DIFF` | Collects `ModifiedPathDiff` entries returned by `diff.modified_diff()`. |
| `DiffOptions::SKIP_TEST_OPS` | `JsonDiff::SKIP_TEST_OPS` | Emits `replace` without a preceding `test` operation in generated patches. |
| `DiffOptions::TOLERATE_ASSOCIATIVE_ARRAYS` | `JsonDiff::TOLERATE_ASSOCIATIVE_ARRAYS` | Accepted as a no-op; Rust JSON values already distinguish objects from arrays. |

## `PatchFlags` and `PointerFlags`

- `PatchFlags::STRICT_MODE` (`JsonPatch::STRICT_MODE`): rejects adding a non-integer key to an empty JSON array `[]` instead of coercing it into `{}`.
- `PatchFlags::ALLOW_URI_FRAGMENT_POINTERS`: opts into `#/...` URI fragment pointers during `JsonPatch::apply` (enabled automatically on patches returned by `JsonDiff` with `DiffOptions::JSON_URI_FRAGMENT_ID`).
- `PointerFlags::RECURSIVE_KEY_CREATION`: creates missing intermediate objects (or arrays for `"0"`) during `JsonPointer::add` (default flag for `JsonPointer::add`).
- `PointerFlags::STRICT_MODE`: disallows empty-array-to-object coercion during `JsonPointer::add`.
- `PointerFlags::SKIP_IF_ISSET`: skips writing when the target already holds a non-null value.
