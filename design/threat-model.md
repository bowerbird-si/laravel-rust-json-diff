# Threat model: laravel-rust-json-diff

This package diffs, hashes, pointers, and patches JSON documents, including RFC 6902 JSON Patch
and RFC 7396 JSON Merge Patch. Both input JSON documents and incoming patches frequently cross an
untrusted boundary (for example, HTTP `PATCH` request bodies, webhooks, API payloads, or stored
user documents).

## Assets and security goals

1. **Availability (CPU, stack, and heap):** untrusted documents, pointers, or patches must not
   trigger stack overflows, unbounded memory growth, or quadratic/exponential CPU exhaustion.
2. **State integrity:** a failed RFC 6902 patch in default (`stop_on_error = true`) mode must not
   leave the caller's document partially mutated.
3. **Fail-closed parsing and indexing:** malformed JSON Pointers, invalid array indices (leading
   zeros, negative indices, out-of-bounds indices, integer overflow), unknown patch operations, or
   missing/wrongly typed operation fields must fail with typed errors rather than panicking or
   silently corrupting data.
4. **No unsafe memory access:** all library crates forbid `unsafe` code (`#![forbid(unsafe_code)]`)
   and deny `unwrap`/`expect`.

## Trust boundaries

| Boundary | Input | Threats |
| --- | --- | --- |
| JSON text parsing | Untrusted JSON strings/bytes | Deep nesting stack overflow, oversized payloads |
| `JsonDiff` | Untrusted `original` and `new` JSON values, `skip_paths` | Deep recursion, huge documents, array rearrangement work explosion |
| `JsonPatch` | Untrusted patch arrays (RFC 6902) | Huge op counts, exponential `copy` amplification ("patch bombs"), deep pointers, partial mutation on error, integer overflow on array indices |
| `JsonMergePatch` | Untrusted merge patches (RFC 7396) | Deep recursion, oversized resulting documents |
| `JsonPointer` | Untrusted RFC 6901 pointer strings and path segments | Very deep pointers, huge percent-encoded strings, invalid array indices (`01`, `-1`, `usize::MAX`) |
| `JsonHash` | Untrusted JSON values | Deep recursion, large intermediate byte buffers |
| `JsonValueReplace` | Untrusted JSON values and path filter regex | Deep recursion, ReDoS from untrusted regex, replacement amplification |

## Enforced resource limits (`Limits`)

Every public entry point accepts or uses a bounded `Limits` configuration with safe defaults:

| Limit | Default | Purpose |
| --- | --- | --- |
| `max_depth` | `64` | Maximum nesting depth for JSON values, pointer traversal, diff recursion, merge patch recursion, and hashing. Prevents stack overflow. |
| `max_document_bytes` | `4 * 1024 * 1024` (4 MiB) | Maximum input JSON byte length (when parsing from `&str`/`&[u8]`) and estimated serialized byte budget for values produced by `JsonPatch::apply`, `JsonMergePatch::apply`, `JsonPointer::add`, and `JsonValueReplace::process`. Prevents memory exhaustion and `copy`-bomb amplification. |
| `max_nodes` | `100_000` | Maximum total JSON nodes (scalars, array elements, object entries) in an input or output document. Checked on inputs and re-checked incrementally on every patch operation (`add`, `copy`, `replace`) and merge/replace step so exponential `copy` amplification fails before allocating unbounded memory. |
| `max_patch_ops` | `10_000` | Maximum number of operations accepted by `JsonPatch::import` and executed by `JsonPatch::apply`. |
| `max_pointer_segments` | `64` | Maximum number of segments in a JSON Pointer (`JsonPointer::split_path`, `add`, `get`, `remove`). |
| `max_regex_size` | `64 * 1024` (64 KiB) | Compiled size limit for the optional `JsonValueReplace` path filter regex (using the linear-time `regex` crate, which does not backtrack). |

## Specific mitigations

- **Exponential `copy` amplification ("patch bomb"):** before executing a `copy` (or `add`/`replace`
  whose value is large), the patch engine computes the node count and estimated byte size of the
  value being inserted and verifies that `current_nodes + added_nodes <= max_nodes` and
  `current_bytes + added_bytes <= max_document_bytes` and resulting depth `<= max_depth`, before
  cloning or inserting the subtree.
- **Atomic `JsonPatch::apply` when `stop_on_error = true`:** operations execute on a working copy
  (or validated transaction) and only replace the caller's document if every operation succeeds,
  satisfying RFC 6902 Section 5.
- **Array index validation (RFC 6901 Section 4):** array indices accept only `"0"` or
  `[1-9][0-9]*` fitting in `usize` and within bounds (`<= len` for `add`, `< len` for `get`/`remove`).
  Leading zeros (`"00"`, `"01"`), signs (`"+1"`, `"-1"`), scientific notation (`"1e0"`), and
  overflows are rejected.
- **`move` into descendant (RFC 6902 Section 4.4):** explicitly rejected before mutation (in addition
  to failing naturally after removal), preventing ambiguous state.
- **Non-cryptographic hash disclaimer:** `JsonHash::xor_hash` uses MD5 + XOR strictly for
  structural equivalence matching in `JsonDiff::REARRANGE_ARRAYS` parity with `swaggest/json-diff`.
  It is NOT a cryptographic hash and must never be used for security, authentication, or integrity
  verification; this is documented prominently in rustdoc and `docs/security.md`.
- **ReDoS resistance:** `JsonValueReplace` compiles path filters with the `regex` crate (finite
  automaton, linear-time matching, no backtracking) and enforces `max_regex_size`.
- **No panics on untrusted input:** all arithmetic uses checked operations; library code denies
  `unwrap` and `expect`.

## Out of scope / application responsibilities

- **HTTP body size limits and rate limiting:** the host application must enforce HTTP request body
  size limits and rate limits before passing request bodies to this crate.
- **Authorization on patched paths:** RFC 6902 / RFC 7396 patches can modify any path in the target
  document (for example, changing a user's `role` or `is_admin` field). Applications accepting
  client-supplied patches must validate allowed paths or project the patched result onto an explicit
  allowlisted DTO before persisting.
- **Duplicate object keys in raw JSON text:** `serde_json` follows standard last-key-wins semantics
  when deserializing JSON text into a map; applications requiring strict rejection of duplicate keys
  in raw JSON must validate input JSON syntax at the boundary.
