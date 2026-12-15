# Troubleshooting

Diagnose common errors from `JsonDiff`, `JsonPatch`, `JsonMergePatch`, `JsonPointer`, `JsonValueReplace`, and `JsonDiffServiceProvider`.

## `Error::TestFailed` when applying a patch

- **Symptom:** `JsonPatch::apply` returns `Err(Error::TestFailed { op_index, path, actual_kind })` and the target document did not change.
- **Cause:** A `test` operation checked that the document at `path` equals the expected value per RFC 6902 Section 4.6 (distinct `{}` vs `[]`, mathematical equality on parsed 64-bit integers and IEEE 754 `f64` floats such as `1 == 1.0` without rounding 64-bit integers through `f64`), and the actual value differed. Raw document values are intentionally omitted from the error to avoid leaking sensitive payloads in logs.
- **Fix:** Inspect `op_index`, `path`, and `actual_kind` to locate the mismatch, re-compute the patch against the current document, or pass `DiffOptions::SKIP_TEST_OPS` when generating patches if optimistic concurrency checks are not wanted.

## `Error::Path` with `JsonPointerError::InvalidArrayIndex`

- **Symptom:** Patching or reading an array element fails with `Invalid key for array operation` or `Key not found`.
- **Cause:** RFC 6901 allows only `"0"` or digits without leading zeros (`[1-9][0-9]*`) for array indices, plus `"-"` for `add` append. Segments such as `"01"`, `"+1"`, `"-1"`, or `"1e0"` are rejected. This error also appears under `PatchFlags::STRICT_MODE` when adding an object key to an empty array `[]`.
- **Fix:** Use canonical zero-based array indices, or ensure the target value is a JSON object `{}` before adding named properties.

## `Error::Path` with `JsonPointerError::NonExistentPathItem`

- **Symptom:** `add` fails with `Non-existent path item: <key>`.
- **Cause:** RFC 6902 `add` requires every parent object along the pointer to exist already.
- **Fix:** Add the parent object first (for example `{"op": "add", "path": "/a", "value": {}}`), or use `JsonPointer::add` with `PointerFlags::RECURSIVE_KEY_CREATION` when constructing documents directly.

## `Error::Path` with `JsonPointerError::MoveIntoSelfChild`

- **Symptom:** A `move` operation fails with `Cannot move a location into a proper child of itself`.
- **Cause:** RFC 6902 Section 4.4 forbids moving a value from `/a` into `/a/b`.
- **Fix:** Move to a non-descendant target path.

## `Error::LimitExceeded` on large or deeply nested payloads

- **Symptom:** Parsing, diffing, or applying a patch fails with `LimitError::DepthExceeded`, `LimitError::NodesExceeded`, `LimitError::DocumentBytesExceeded`, `LimitError::PatchOpsExceeded`, `LimitError::PointerSegmentsExceeded`, `LimitError::WorkBudgetExceeded`, or `LimitError::DiagnosticsBudgetExceeded`.
- **Cause:** The input, the projected output (such as repeated `copy` or replacement operations), or cumulative work steps exceeded the active `Limits`.
- **Fix:** For trusted large documents, raise the relevant bound via `Limits::with_max_*` or the `JSON_DIFF_MAX_*` environment variables (note that depth is clamped at `HARD_MAX_DEPTH = 256`). Keep conservative limits on untrusted HTTP endpoints.

## `Error::InvalidRegex` in `JsonValueReplace`

- **Symptom:** `JsonValueReplace::with_path_filter` fails to compile the pattern.
- **Cause:** The pattern has invalid Rust regex syntax, uses PCRE features like lookaround/backreferences, or exceeds `Limits::max_regex_size`.
- **Fix:** Pass an undelimited Rust regex (for example `".*/data/.*"`) and keep the compiled regex under `max_regex_size`.

## Application boot fails with `ConfigError::ZeroLimit`

- **Symptom:** `app.boot().await` returns a 500 error naming a `JSON_DIFF_MAX_*` variable.
- **Cause:** One of the `JSON_DIFF_MAX_*` environment variables was set to `0`.
- **Fix:** Set every `JSON_DIFF_MAX_*` variable to a positive integer.
