# Security

Review the trust boundaries, resource limits, atomic rollback guarantees, and application responsibilities when processing untrusted JSON documents and patches.

## What the package enforces

Every entry point in `laravel-rust-json-diff-core` and `laravel-rust-json-diff` enforces a [`Limits`](configuration.md#core-limits-builder) policy by default:

- **Depth bound (`max_depth`, default `64`):** Measured iteratively with an explicit stack before recursion in `JsonDiff`, `JsonPatch`, `JsonMergePatch`, `JsonPointer`, `JsonHash`, and `JsonValueReplace`. Deeply nested JSON cannot overflow the call stack.
- **Document byte and node bounds (`max_document_bytes`, default 4 MiB; `max_nodes`, default `100_000`):** Enforced on raw JSON text input and re-checked incrementally before every `add`, `copy`, and `replace` operation. Exponential `copy` amplification ("patch bombs") fails with `LimitError::NodesExceeded` or `LimitError::DocumentBytesExceeded` before allocating unbounded memory.
- **Patch operation bound (`max_patch_ops`, default `10_000`):** Enforced during both `JsonPatch::import_with_limits` and `JsonPatch::apply_with_limits` (including programmatically constructed patches).
- **Pointer segment bound (`max_pointer_segments`, default `64`):** Enforced during `JsonPointer::split_path_with_limits` and all pointer operations.
- **Atomic RFC 6902 application:** `JsonPatch::apply` executes against a working copy and commits only when every operation succeeds, so a failed `test`, invalid pointer, or limit error leaves the caller's document unchanged.
- **Hard limit aborts in continue-on-error mode:** Even when calling `JsonPatch::apply_continue_on_error_with_limits`, any `LimitError` aborts remaining operations immediately.
- **Linear-time path filtering:** `JsonValueReplace` uses Rust's finite-automaton `regex` crate (no backtracking ReDoS) with a compiled size cap (`max_regex_size`, default 64 KiB).
- **Memory safety:** Both library crates enforce `#![forbid(unsafe_code)]` and deny `unwrap`/`expect`.

## `JsonHash::xor_hash` is not cryptographic

`JsonHash::xor_hash` reproduces the MD5 + XOR structural hash from `swaggest/json-diff` solely for array rearrangement parity (`DiffOptions::REARRANGE_ARRAYS`). It is not collision-resistant and must never be used for security checks, authentication, signing, or integrity verification.

## Application responsibilities

- **Enforce HTTP body limits and rate limiting:** Cap request body sizes at your web server or middleware layer before reading untrusted JSON or patch payloads into memory.
- **Authorize patched fields:** RFC 6902 and RFC 7396 patches can overwrite arbitrary paths in a JSON document (such as `role`, `is_admin`, or `price`). Either validate patch paths against an explicit allowlist before applying, or deserialize the patched JSON into an allowlisted DTO before persisting changes.
- **Handle duplicate JSON keys at the parser boundary:** `serde_json` follows last-key-wins semantics for duplicate keys in raw JSON text. If your application requires rejecting duplicate keys in raw payloads, validate the raw JSON text before decoding.

## Threat model and vulnerability reporting

- Full threat model: [design/threat-model.md](../design/threat-model.md).
- Vulnerability disclosure policy: [SECURITY.md](../SECURITY.md).
