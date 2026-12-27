# Changelog

All notable changes to this package. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow the package standards'
versioning rules: while the version is `0.x`, a minor release may break, a patch never does.

## [Unreleased]

## [0.4.0] - 2026-12-27

Requires `laravel-rust` 0.7 (was 0.5).

### Changed

- **Breaking:** requires `laravel-rust` 0.7 (was 0.5).

### Migration from 0.3
Update your dependencies in `Cargo.toml`.
Before:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-json-diff = "0.3"
```

After:

```toml
[dependencies]
laravel-rust = "0.7"
laravel-rust-json-diff = "0.4"
```

If you use only `laravel-rust-json-diff-core`, update it to `"0.4"`. The core crate remains independent of Laravel.

## [0.3.0] - 2026-12-23

Requires `laravel-rust` 0.5 (was 0.4).

### Changed

- **Breaking:** requires `laravel-rust` 0.5 (was 0.4).

### Added

- A Discord community badge, a "Questions and help" contact in the issue chooser and `SUPPORT.md`.

### Fixed

- The install commands and requirement lines in the README and the guides name the current versions.

### Migration from 0.2

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-json-diff = "0.2"
```

After:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-json-diff = "0.3"
```

If you use only `laravel-rust-json-diff-core`, update it to `"0.3"`. The core crate remains independent of Laravel.

## [0.2.0] - 2026-12-17

Requires `laravel-rust` 0.4 (was 0.3).

### Changed

- **Breaking:** requires `laravel-rust` 0.4 (was 0.3).

### Migration from 0.1

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.3"
laravel-rust-json-diff = "0.1"
```

After:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-json-diff = "0.2"
```

If you use only `laravel-rust-json-diff-core`, update it to `"0.2"`. The core crate remains independent of Laravel.

## [0.1.0] - 2026-12-15

### Added

- Framework-free `laravel-rust-json-diff-core` crate porting `swaggest/json-diff` v3.12.1:
  - `JsonDiff` with key-order normalization, `REARRANGE_ARRAYS` (unique-key and hash matching), `STOP_ON_DIFF`, `JSON_URI_FRAGMENT_ID`, `SKIP_JSON_PATCH`, `SKIP_JSON_MERGE_PATCH`, `COLLECT_MODIFIED_DIFF`, `SKIP_TEST_OPS`, and `skip_paths`.
  - `JsonPatch` (RFC 6902) import, export, builder, atomic application, transactional continue-on-error mode, and redacted metadata diagnostics.
  - `JsonMergePatch` (RFC 7396) apply and round-trip diff generation with `UnrepresentableMergePatch` detection.
  - `JsonPointer` (RFC 6901) escape, build, split, get, add, and remove with strict tilde/percent/UTF-8 validation and canonical array indexing.
  - `JsonHash` structural MD5 + XOR hashing and `JsonValueReplace` recursive replacement with bounded linear-time path regex filtering.
  - Configurable `Limits` (`max_depth` with `HARD_MAX_DEPTH = 256`, `max_document_bytes`, `max_nodes`, `max_patch_ops`, `max_pointer_segments`, `max_regex_size`, `max_work_steps`) enforced during streaming JSON parsing and before allocation or mutation.
- Laravel for Rust 0.3 adapter crate `laravel-rust-json-diff` (`JsonDiffServiceProvider`, `JsonDiffConfig`, `JsonDiffService`, `try_new`, `JSON_DIFF_*` environment variables, quickstart example).
- 150 PHP 8.5.12 parity fixtures (including RFC 6902, RFC 7396, and RFC 6901 example vectors), four seeded libFuzzer targets, threat model, and user documentation.
