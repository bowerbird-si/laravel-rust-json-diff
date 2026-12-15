#![no_main]

use laravel_rust_json_diff_core::{JsonPatch, Limits, PatchFlags};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default()
        .with_max_depth(32)
        .with_max_document_bytes(64 * 1024)
        .with_max_nodes(2_000)
        .with_max_patch_ops(128)
        .with_max_pointer_segments(32)
        .with_max_work_steps(50_000);

    let (doc_bytes, patch_bytes) = match data.iter().position(|&b| b == 0) {
        Some(idx) => (&data[..idx], &data[idx + 1..]),
        None => (b"{}".as_slice(), data),
    };

    let Ok(doc_orig) = limits.parse_json_slice(doc_bytes) else {
        return;
    };
    let Ok(patch_val) = limits.parse_json_slice(patch_bytes) else {
        return;
    };

    if let Ok(mut patch) = JsonPatch::import_with_limits(&patch_val, &limits) {
        let mut atomic_doc = doc_orig.clone();
        match patch.apply_with_limits(&mut atomic_doc, &limits) {
            Ok(()) => {
                assert!(limits.validate_value(&atomic_doc).is_ok());
            }
            Err(_) => {
                // RFC 6902 §5 atomicity invariant: failed apply must not mutate document.
                assert_eq!(atomic_doc, doc_orig);
            }
        }

        let mut continue_doc = doc_orig.clone();
        patch.set_flags(PatchFlags::STRICT_MODE);
        let _ = patch.apply_continue_on_error_with_limits(&mut continue_doc, &limits);
        // Transactional per-op invariant: resulting document always stays within limits.
        assert!(limits.validate_value(&continue_doc).is_ok());
    }
});
