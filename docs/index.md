# laravel-rust-json-diff

Rust port of [`swaggest/json-diff`](https://github.com/swaggest/json-diff): JSON diff, key-order rearrangement, RFC 6902 patch, RFC 7396 merge patch, and RFC 6901 pointer for Laravel for Rust.

It compares JSON documents while preserving key order, rearranges arrays to minimize diffs, generates and applies RFC 6902 JSON Patch and RFC 7396 JSON Merge Patch payloads, evaluates RFC 6901 JSON Pointers, computes `JsonHash` structural hashes, and performs recursive value replacement. Every operation enforces configurable depth, document size, node count, and patch operation limits. It ships a framework-free core crate (`laravel-rust-json-diff-core`) and a Laravel for Rust 0.5 adapter (`laravel-rust-json-diff`).

| If you want to… | Read |
| --- | --- |
| Install the package and run your first diff and patch | [Getting started](getting-started.md) |
| Configure options, environment variables, and resource limits | [Configuration](configuration.md) |
| Follow end-to-end recipes for diffs, patches, pointers, and replacements | [Cookbook](cookbook.md) |
| Map PHP classes, option constants, and exceptions to Rust | [Migrating from PHP](migrating-from-php.md) |
| Diagnose patch, pointer, regex, or limit errors | [Troubleshooting](troubleshooting.md) |
| Review trust boundaries, amplification limits, and hashing caveats | [Security](security.md) |

See the [README](../README.md#differences-from-php) for every deliberate difference from the PHP package.

Community package, not affiliated with Laravel.
