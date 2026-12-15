#![no_main]

use laravel_rust_json_diff_core::{JsonPatch, Limits, PatchFlags};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default()
        .with_max_depth(32)
        .with_max_document_bytes(64 * 1024)
        .with_max_nodes(2_000)
        .with_max_patch_ops(128)
        .with_max_pointer_segments(32);

    // Split input on NUL byte into (doc_json, patch_json)
    let (doc_bytes, patch_bytes) = match data.iter().position(|&b| b == 0) {
        Some(idx) => (&data[..idx], &data[idx + 1..]),
        None => (b"{}".as_slice(), data),
    };

    let Ok(mut doc) = limits.parse_json_slice(doc_bytes) else {
        return;
    };
    let Ok(patch_val) = limits.parse_json_slice(patch_bytes) else {
        return;
    };

    if let Ok(mut patch) = JsonPatch::import_with_limits(&patch_val, &limits) {
        let mut doc_copy = doc.clone();
        let _ = patch.apply_with_limits(&mut doc, &limits);
        patch.set_flags(PatchFlags::STRICT_MODE);
        let _ = patch.apply_continue_on_error_with_limits(&mut doc_copy, &limits);
    }
});
