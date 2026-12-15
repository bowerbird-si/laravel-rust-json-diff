# Conformance fixtures

This repository owns the PHP parity fixtures for ports of `swaggest/json-diff` v3.12.1.
Both `laravel-rust-json-diff` and `laravel-go-json-diff` validate their implementations
against these fixtures.

## Structure

- `conformance/php/` — Composer project pinning `swaggest/json-diff` `v3.12.1` and the
  deterministic generator script (`generate.php`).
- `conformance/cases/` — Input scenarios grouped by feature:
  - `diff.json` — `JsonDiff` options, rearrangement, skip paths, counts, partial diffs, patches, and merge patches.
  - `patch.json` — `JsonPatch` import/export, validation errors, `apply`, `stop_on_error`, `STRICT_MODE`, and `test`.
  - `rfc6902-examples.json` — Official RFC 6902 (JSON Patch) Appendix A and Section 4.1 example vectors, executed through `swaggest/json-diff`.
  - `rfc7396-examples.json` — Official RFC 7396 (JSON Merge Patch) Appendix A and Section 3 example vectors, executed through `swaggest/json-diff`.
  - `pointer.json` — `JsonPointer` (`escapeSegment`, `buildPath`, `splitPath`, `get`, `add`, `remove`) including RFC 6901 Sections 5 and 6 examples.
  - `hash-and-replace.json` — `JsonHash::xorHash` byte-level outputs and `JsonValueReplace::process`.
- `conformance/fixtures/` — Generated outputs from the pinned PHP environment, with provenance in `manifest.json`.

## Case count rule

`[fixtures] count` in `parity.toml` equals the total number of case entries across all
JSON files listed in `conformance/fixtures/manifest.json` (`case_count`).

## Standard vector provenance

- **RFC 6902** ("JavaScript Object Notation (JSON) Patch", P. Bryan & M. Nottingham, IETF, April 2013, <https://www.rfc-editor.org/rfc/rfc6902>):
  Appendix A examples A.1–A.12, A.14–A.16 and Section 4.1 missing-object error example (Appendix A.13 rejects an operation object containing duplicate `"op"` members at the JSON Patch level; standard JSON decoders such as PHP's `json_decode` and `serde_json` apply last-key-wins object decoding before patch import inspects the decoded structure).
- **RFC 7396** ("JSON Merge Patch", P. Hoffman & J. Snell, IETF, October 2014, <https://www.rfc-editor.org/rfc/rfc7396>):
  Section 3 example document and all 15 Appendix A test cases.
- **RFC 6901** ("JavaScript Object Notation (JSON) Pointer", P. Bryan, K. Zyp & M. Nottingham, IETF, April 2013, <https://www.rfc-editor.org/rfc/rfc6901>):
  All 12 Section 5 JSON string representation examples and all 12 Section 6 URI fragment identifier representation examples.

## Regenerating

```sh
scripts/kit parity regenerate
scripts/kit parity check
```
