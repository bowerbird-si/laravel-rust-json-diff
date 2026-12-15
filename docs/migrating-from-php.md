# Migrating from PHP

Map classes, methods, option constants, and exceptions from `swaggest/json-diff` v3.12.1 to `laravel-rust-json-diff`, and review every deliberate difference from PHP.

## Class and method mapping

| PHP (`Swaggest\JsonDiff\...`) | Rust (`laravel_rust_json_diff::...`) |
| --- | --- |
| `new JsonDiff($orig, $new, $opts, $skip)` | `JsonDiff::with_skip_paths(&orig, &new, opts, &skip)?` |
| `$diff->getDiffCnt()` / `getAddedCnt()` / `getRemovedCnt()` / `getModifiedCnt()` | `diff.diff_cnt()` / `added_cnt()` / `removed_cnt()` / `modified_cnt()` |
| `$diff->getAdded()` / `getAddedPaths()` | `diff.added()` / `diff.added_paths()` |
| `$diff->getRemoved()` / `getRemovedPaths()` | `diff.removed()` / `diff.removed_paths()` |
| `$diff->getModifiedOriginal()` / `getModifiedNew()` / `getModifiedPaths()` | `diff.modified_original()` / `modified_new()` / `modified_paths()` |
| `$diff->getModifiedDiff()` (`ModifiedPathDiff`) | `diff.modified_diff()` (`&[ModifiedPathDiff]`) |
| `$diff->getRearranged()` | `diff.rearranged()` |
| `$diff->getPatch()` / `getMergePatch()` | `diff.patch()` / `diff.merge_patch()` |
| `JsonPatch::import($data)` / `export($patch)` | `JsonPatch::import(&data)?` / `patch.export()` |
| `$patch->op(new Add(...))` | `patch.op(PatchOp::add(...))` |
| `$patch->setFlags(JsonPatch::STRICT_MODE)` | `patch.set_flags(PatchFlags::STRICT_MODE)` |
| `$patch->apply($doc, true)` | `patch.apply(&mut doc)?` |
| `$patch->apply($doc, false)` | `patch.apply_continue_on_error(&mut doc)` |
| `JsonMergePatch::apply($doc, $patch)` | `JsonMergePatch::apply(&mut doc, &patch)?` |
| `JsonPointer::escapeSegment($k, $uri)` | `JsonPointer::escape_segment(k, uri)` (or `escape_segment_php_compat`) |
| `JsonPointer::buildPath($segs, $uri)` | `JsonPointer::build_path(&segs, uri)` |
| `JsonPointer::splitPath($path)` | `JsonPointer::split_path(path)?` |
| `JsonPointer::get($doc, $segs)` / `getByPointer($doc, $p)` | `JsonPointer::get(&doc, &segs)?` / `get_by_pointer(&doc, p)?` |
| `JsonPointer::add($doc, $segs, $val, $flags)` | `JsonPointer::add(&mut doc, &segs, val, flags)?` |
| `JsonPointer::remove($doc, $segs, $flags)` | `JsonPointer::remove(&mut doc, &segs, flags)?` |
| `(new JsonHash($opts))->xorHash($data, $path)` | `JsonHash::new(opts).xor_hash(&data, path)?` |
| `(new JsonValueReplace($s, $r, $re))->process($data)` | `JsonValueReplace::with_path_filter(s, r, re)?.process(&data)?` |

## Before and after

PHP:

```php
$diff = new JsonDiff(
    json_decode($originalJson),
    json_decode($newJson),
    JsonDiff::REARRANGE_ARRAYS | JsonDiff::COLLECT_MODIFIED_DIFF
);
$patch = $diff->getPatch();
$patch->apply($original);
```

Rust:

```rust
use laravel_rust_json_diff::{DiffOptions, Error, JsonDiff};
use serde_json::Value;

fn apply_diff(original: &mut Value, updated: &Value) -> Result<(), Error> {
    let diff = JsonDiff::new(
        original,
        updated,
        DiffOptions::REARRANGE_ARRAYS | DiffOptions::COLLECT_MODIFIED_DIFF,
    )?;
    if let Some(patch) = diff.patch() {
        patch.apply(original)?;
    }
    Ok(())
}
```

## Deliberate differences from PHP

Every diverged row in [`parity.toml`](../parity.toml) is listed below:

1. **`TOLERATE_ASSOCIATIVE_ARRAYS` flags (`diff.option.tolerate_associative_arrays`, `patch.flags.tolerate_associative_arrays`, `pointer.flags.tolerate_associative_arrays`):** Rust's `serde_json::Value` always distinguishes JSON objects from JSON arrays at the type level. All three constants are accepted as no-ops so ported option masks compile cleanly.
2. **Arbitrary PHP class instances in `JsonPointer` (`pointer.php_objects`):** Rust operates on `serde_json::Value` rather than dynamic PHP objects with `__get`/`__set`/`__isset`/`__unset` magic methods. Serialize custom structs with `serde_json::to_value` before calling `JsonPointer`.
3. **`SKIP_JSON_MERGE_PATCH` return value (`diff.option.skip_json_merge_patch`):** With `DiffOptions::SKIP_JSON_MERGE_PATCH` (or `STOP_ON_DIFF`), `JsonDiff::merge_patch()` returns `None` instead of PHP's `{}` fallback, distinguishing a skipped merge patch from a valid empty object patch.
4. **Object↔array transitions in `JsonDiff` (`diff.object_array_transition`):** When a value transitions between a JSON object and a JSON array, Rust emits a whole-value replacement in the generated RFC 6902 patch and the full target container in the merge patch so round-trip application preserves the target container type, whereas PHP iterates members in the same namespace.
5. **Dense JSON arrays after `REARRANGE_ARRAYS` shrink (`diff.rearrange_shrink_dense`):** When `REARRANGE_ARRAYS` removes earlier elements from an array, PHP's internal sparse-indexed array can serialize as a JSON object (`{"1": ..., "2": ...}`) in `getRearranged()` and `getMergePatch()`. Rust always returns a valid dense JSON array.
6. **RFC 6902 `test` equality (`patch.apply.test_rfc6902_equality`):** `test` compares containers by type (`{}` != `[]`) and compares parsed `serde_json::Number` values (64-bit signed/unsigned integers and IEEE 754 `f64` floats) by mathematical value without rounding 64-bit integers through `f64` (`1 == 1.0`, `2^53 + 1 != 2^53`) per RFC 6902 Section 4.6 (fractional literals parsed via `serde_json` retain IEEE 754 `f64` precision). PHP delegates to `JsonDiff`, which treats `{}` as equal to `[]` and rejects `1` vs `1.0`. (`JsonValueReplace` retains PHP-style strict scalar equality where `1` != `1.0`, while still distinguishing `{}` from `[]`.)
7. **Atomic `JsonPatch::apply` and transactional continue mode (`patch.apply.atomic_rollback`):** On error in default stop-on-error mode, Rust executes against a working copy and commits only when all operations succeed per RFC 6902 Section 5. In continue-on-error mode, each individual operation is transactional and hard limit failures abort immediately without leaving partial edits behind.
8. **Strict RFC 6902 JSON-string pointers (`patch.flags.uri_fragment_pointers`):** `JsonPatch::apply` accepts only JSON-string pointers (`/...`) by default per RFC 6902. Pass `PatchFlags::ALLOW_URI_FRAGMENT_POINTERS` to opt into `#/...` URI fragment pointers (set automatically by `JsonDiff` when `DiffOptions::JSON_URI_FRAGMENT_ID` is enabled).
9. **Redacted patch error metadata (`patch.errors.metadata`):** PHP's patch exceptions (`InvalidFieldTypeException`, `MissingFieldException`, `UnknownOperationException`, `PathException`, `PatchTestOperationFailedException`) map to typed `Error` variants carrying bounded metadata (`op_index`, `field`, `op`, `path`, `actual_kind`) while redacting raw document and operation values from error values and `Debug` output.
10. **RFC 7396 non-object target with `{}` or null-only patch (`merge_patch.apply.non_object_empty_patch`):** `JsonMergePatch::apply([1, 2], {})` and `JsonMergePatch::apply([1, 2], {"a": null})` both produce `{}` per RFC 7396 Section 2 (PHP left `[1, 2]` unchanged when no non-null member was present).
11. **Unchanged non-object roots and null members in merge patch generation (`merge_patch.diff.unchanged_and_null_members`):** For unchanged scalars or arrays, `JsonDiff::merge_patch()` returns the target value rather than PHP's `{}` (which would turn the scalar or array into an empty object on apply). When any object member (including nested members inside newly introduced objects or scalar/array-to-object replacements) is introduced or updated to `null`, `JsonMergePatch::diff` returns `Error::UnrepresentableMergePatch` and `JsonDiff::merge_patch()` returns `None` (with `unrepresentable_merge_path()` reporting the path) because RFC 7396 reserves `null` for deletion.
12. **RFC 6901 URI fragment encoding and strict escapes (`pointer.uri_fragment_rfc3986`):** `JsonPointer::escape_segment(k, true)` uses RFC 3986 `%20` for spaces (use `escape_segment_php_compat` if you specifically need PHP's `+` form encoding). `split_path` percent-decodes URI fragments once before splitting, preserves literal `+`, rejects malformed `%XX` escapes and invalid UTF-8, and rejects invalid tilde escapes (`~2` or trailing `~`).
13. **Root pointer removal (`pointer.remove.root`):** Removing the root pointer (`""`) returns `JsonPointerError::CannotRemoveRoot` rather than silently succeeding while leaving the root unchanged.
14. **Regex syntax in `JsonValueReplace` (`value_replace.path_filter_regex`):** Pass standard Rust regular expressions (for example `".*/data/.*"`) rather than PHP PCRE-delimited patterns (`"~.*/data/.*~"`). Both raw pattern length and compiled size are bounded by `max_regex_size`.
15. **Bounded untrusted inputs:** Every operation enforces [`Limits`](configuration.md#core-limits-builder) (`max_depth`, `max_document_bytes`, `max_nodes`, `max_patch_ops`, `max_pointer_segments`, `max_regex_size`, `max_work_steps`) to prevent stack overflows, memory amplification, and quadratic work.
