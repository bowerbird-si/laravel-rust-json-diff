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
| `JsonPointer::escapeSegment($k, $uri)` | `JsonPointer::escape_segment(k, uri)` |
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

### Diverged abilities (in `parity.toml`)

1. **`JsonDiff::TOLERATE_ASSOCIATIVE_ARRAYS` (`diff.option.tolerate_associative_arrays`):** Rust's `serde_json::Value` always distinguishes JSON objects from JSON arrays at the type level. The `DiffOptions::TOLERATE_ASSOCIATIVE_ARRAYS` constant is accepted as a no-op so port code can map option masks cleanly.
2. **`JsonPatch::TOLERATE_ASSOCIATIVE_ARRAYS` (`patch.flags.tolerate_associative_arrays`):** Same reason as above; `PatchFlags::TOLERATE_ASSOCIATIVE_ARRAYS` is accepted as a no-op.
3. **Arbitrary PHP class instances in `JsonPointer` (`pointer.php_objects`):** Rust operates on `serde_json::Value` rather than dynamic PHP objects with `__get`/`__set`/`__isset`/`__unset` magic methods. Serialize custom structs with `serde_json::to_value` before calling `JsonPointer`.

### Safety and RFC refinements

- **Atomic `JsonPatch::apply`:** On error in default mode (`stop_on_error = true`), PHP may leave earlier operations applied to `$original`. Rust executes against a working copy and commits only when all operations succeed, matching RFC 6902 Section 5.
- **Bounded untrusted inputs:** Every operation enforces [`Limits`](configuration.md#core-limits-builder) (`max_depth`, `max_document_bytes`, `max_nodes`, `max_patch_ops`, `max_pointer_segments`, `max_regex_size`) to prevent stack overflows and `copy`-bomb memory exhaustion.
- **Dense JSON arrays after `REARRANGE_ARRAYS` shrink:** When `REARRANGE_ARRAYS` removes an earlier element from an array, PHP's internal sparse-indexed array can serialize as a JSON object (`{"1": ..., "2": ...}`) in `getRearranged()` and `getMergePatch()`. Rust always returns a valid dense JSON array while producing the same diff counts and RFC 6902 patch.
- **RFC 7396 non-object target with `{}` or null-only patch:** `JsonMergePatch::apply([1, 2], {})` and `JsonMergePatch::apply([1, 2], {"a": null})` both produce `{}` per RFC 7396 Section 2 (PHP left `[1, 2]` unchanged when no non-null member was present).
- **Regex syntax in `JsonValueReplace`:** Pass standard Rust regular expressions (for example `".*/data/.*"`) rather than PHP PCRE-delimited patterns (`"~.*/data/.*~"`).
