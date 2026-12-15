#![no_main]

use laravel_rust_json_diff_core::{Error, JsonPatch, Limits, PatchFlags};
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

        // Full continue-mode check + per-operation transactional rollback check.
        patch.set_flags(PatchFlags::STRICT_MODE);
        let mut continue_doc = doc_orig.clone();
        let continue_errs = patch.apply_continue_on_error_with_limits(&mut continue_doc, &limits);
        assert!(limits.validate_value(&continue_doc).is_ok());

        // Compare against step-by-step atomic single-op application when no cumulative work-budget
        // exhaustion intervened; and on every single-op failure verify exact snapshot preservation.
        let hit_limit = continue_errs
            .iter()
            .any(|e| matches!(e, Error::LimitExceeded(_)));
        let mut step_doc = doc_orig.clone();
        let mut ref_doc = doc_orig;
        for op in patch.operations() {
            let mut single = JsonPatch::new();
            single.set_flags(PatchFlags::STRICT_MODE);
            single.op(op.clone());

            let before = step_doc.clone();
            let errs = single.apply_continue_on_error_with_limits(&mut step_doc, &limits);
            if !errs.is_empty() {
                // Transactional per-op invariant: a failed op in continue mode must not mutate doc.
                assert_eq!(step_doc, before);
            }
            if !hit_limit {
                let _ = single.apply_with_limits(&mut ref_doc, &limits);
            }
        }
        if !hit_limit {
            assert_eq!(continue_doc, ref_doc);
        }
    }
});
