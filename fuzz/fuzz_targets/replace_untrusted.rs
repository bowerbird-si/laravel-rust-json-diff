#![no_main]

use laravel_rust_json_diff_core::{JsonValueReplace, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default()
        .with_max_depth(24)
        .with_max_document_bytes(32 * 1024)
        .with_max_nodes(1_000)
        .with_max_regex_size(8 * 1024)
        .with_max_work_steps(50_000);

    // Split on NUL bytes into (pattern, doc_json, search_json, replace_json)
    let mut parts = data.split(|&b| b == 0);
    let pattern_bytes = parts.next().unwrap_or(&[]);
    let doc_bytes = parts.next().unwrap_or(b"{}");
    let search_bytes = parts.next().unwrap_or(b"\"a\"");
    let replace_bytes = parts.next().unwrap_or(b"\"b\"");

    let Ok(doc) = limits.parse_json_slice(doc_bytes) else {
        return;
    };
    let Ok(search) = limits.parse_json_slice(search_bytes) else {
        return;
    };
    let Ok(replace) = limits.parse_json_slice(replace_bytes) else {
        return;
    };

    let mut replacer = if pattern_bytes.is_empty() {
        JsonValueReplace::with_limits(search, replace, limits)
    } else if let Ok(pattern) = std::str::from_utf8(pattern_bytes) {
        let Ok(r) = JsonValueReplace::with_path_filter_and_limits(search, replace, pattern, limits)
        else {
            return;
        };
        r
    } else {
        return;
    };

    match replacer.process(&doc) {
        Ok(out) => {
            assert!(limits.validate_value(&out).is_ok());
        }
        Err(_) => {
            // Staged affected_paths invariant: failed call leaves affected_paths empty.
            assert!(replacer.affected_paths().is_empty());
        }
    }
});
