# Security

Review the trust boundaries, resource limits, atomic rollback guarantees, and application responsibilities when processing untrusted JSON documents and patches.

## What the package enforces

Every entry point in `laravel-rust-json-diff-core` and `laravel-rust-json-diff` enforces a [`Limits`](configuration.md#core-limits-builder) policy by default:

- **Depth bound (`max_depth`, default `64`, hard ceiling `HARD_MAX_DEPTH = 256`):** Enforced during streaming JSON deserialization (`Limits::parse_json_str`/`parse_json_slice`) and measured iteratively with iterator frames before traversing pre-parsed `serde_json::Value` trees. Rejected owned trees are dropped iteratively so untrusted input cannot overflow the call stack.
- **Document byte and node bounds (`max_document_bytes`, default 4 MiB; `max_nodes`, default `100_000`):** Enforced during streaming JSON parsing and tracked incrementally before every `add`, `copy`, `replace`, `JsonPointer::add`, `JsonMergePatch::apply`, and `JsonValueReplace::process` clone using compact-JSON escaped byte accounting. Exponential `copy` or replacement amplification fails with `LimitError::NodesExceeded` or `LimitError::DocumentBytesExceeded` before allocating unbounded memory.
- **Cumulative work bound (`max_work_steps`, default `1_000_000`):** Charged across diff traversal, array rearrangement, hashing, patch execution (including array shifts), merge patch updates, and value replacement to prevent quadratic CPU exhaustion within valid document and op limits.
- **Patch operation bound (`max_patch_ops`, default `10_000`):** Enforced during `JsonPatch::import_with_limits`, `JsonPatch::apply_with_limits` (including programmatically constructed patches), and `JsonDiff` patch generation.
- **Pointer segment bound and strict RFC 6901 syntax (`max_pointer_segments`, default `64`):** Enforced during `JsonPointer::split_path_with_limits` and all pointer operations. `~0`/`~1` escapes, `%XX` percent-encoding, UTF-8 validity, and canonical array indices are validated fail-closed; RFC 6902 patches accept only JSON-string pointers (`/...`) unless `PatchFlags::ALLOW_URI_FRAGMENT_POINTERS` is explicitly set.
- **Atomic RFC 6902 application and transactional continue mode:** `JsonPatch::apply` executes against a working copy and commits only when every operation succeeds, so a failed `test`, invalid pointer, or limit error leaves the caller's document unchanged. In `apply_continue_on_error_with_limits`, every individual operation is validated before mutation and any `LimitError` aborts immediately without leaving an over-limit write behind.
- **Redacted, bounded error diagnostics:** Failed patch operations (including `Error::TestFailed`) return bounded operation metadata (`op_index`, `field`, `op`, `path`, `actual_kind`) and never embed or log raw document values. Continue-on-error mode bounds total retained diagnostic bytes.
- **Linear-time path filtering:** `JsonValueReplace` caps raw pattern text bytes before constructing `RegexBuilder`, uses Rust's finite-automaton `regex` crate (no backtracking ReDoS) with a compiled size cap (`max_regex_size`, default 64 KiB), and stages `affected_paths` until a call succeeds.
- **Memory safety:** Both library crates enforce `#![forbid(unsafe_code)]` and deny `unwrap`/`expect`.

## `JsonHash::xor_hash` is not cryptographic

`JsonHash::xor_hash` reproduces the MD5 + XOR structural hash from `swaggest/json-diff` solely for array rearrangement parity (`DiffOptions::REARRANGE_ARRAYS`). It is not collision-resistant and must never be used for security checks, authentication, signing, or integrity verification.

## Application responsibilities

- **Enforce HTTP body limits and rate limiting:** Cap request body sizes at your web server or middleware layer before reading untrusted JSON or patch payloads into memory.
- **Authorize both read and write paths:** RFC 6902 `add`, `remove`, `replace`, and `move` mutate or delete `path`, while `copy`, `move`, and `test` also read `from`/`path` (a writable destination can copy a protected source field, and `test` can probe restricted values). Decode pointer segments and authorize read access for `copy`/`move`/`test`, removal permission for `remove`/`move`, and write access for `add`/`replace`/`move`/`copy`—or restrict both input and output documents to allowlisted DTOs.
- **Validate configuration when constructing services directly:** `JsonDiffServiceProvider` rejects zero limits during application boot; when instantiating `JsonDiffService` directly outside the container, use `JsonDiffService::try_new(config)` so zero limits are rejected up front.
- **Handle duplicate JSON keys at the parser boundary:** `serde_json` follows last-key-wins semantics for duplicate keys in raw JSON text. If your application requires rejecting duplicate keys in raw payloads, validate the raw JSON text before decoding.

## Threat model and vulnerability reporting

- Full threat model: [design/threat-model.md](../design/threat-model.md).
- Vulnerability disclosure policy: [SECURITY.md](../SECURITY.md).
