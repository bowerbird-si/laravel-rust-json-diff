#![no_main]

use laravel_rust_json_diff_core::{JsonMergePatch, JsonPointer, Limits, PointerFlags};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default()
        .with_max_depth(32)
        .with_max_document_bytes(64 * 1024)
        .with_max_nodes(2_000)
        .with_max_pointer_segments(32)
        .with_max_work_steps(50_000);

    if let Ok(s) = std::str::from_utf8(data) {
        if let Ok(segs) = JsonPointer::split_path_with_limits(s, &limits) {
            let _ = JsonPointer::build_path(&segs, false);
            let _ = JsonPointer::build_path(&segs, true);
            let mut doc = serde_json::json!({"a": [1, {"b": 2}], "c": null});
            let _ = JsonPointer::get_with_limits(&doc, &segs, &limits);
            let before_add = doc.clone();
            match JsonPointer::add_with_limits(
                &mut doc,
                &segs,
                serde_json::json!(true),
                PointerFlags::RECURSIVE_KEY_CREATION,
                &limits,
            ) {
                Ok(()) => assert!(limits.validate_value(&doc).is_ok()),
                Err(_) => assert_eq!(doc, before_add),
            }
            let _ = JsonPointer::remove_with_limits(&mut doc, &segs, PointerFlags::NONE, &limits);
        }
    }

    let (doc_bytes, patch_bytes) = match data.iter().position(|&b| b == 0) {
        Some(idx) => (&data[..idx], &data[idx + 1..]),
        None => (b"{}".as_slice(), data),
    };
    if let (Ok(mut doc), Ok(patch)) = (
        limits.parse_json_slice(doc_bytes),
        limits.parse_json_slice(patch_bytes),
    ) {
        let snapshot = doc.clone();
        match JsonMergePatch::apply_with_limits(&mut doc, &patch, &limits) {
            Ok(()) => assert!(limits.validate_value(&doc).is_ok()),
            Err(_) => assert_eq!(doc, snapshot),
        }
    }
});
