//! Security and resource-limit tests for untrusted JSON documents, pointers, and patches.

use laravel_rust_json_diff_core::{
    DiffOptions, Error, JsonDiff, JsonHash, JsonMergePatch, JsonPatch, JsonPointer, JsonPointerError,
    JsonValueReplace, LimitError, Limits, PatchOp, PointerFlags,
};
use serde_json::{Value, json};

fn nested_object(depth: usize) -> Value {
    let mut v = json!(1);
    for _ in 0..depth {
        v = json!({ "a": v });
    }
    v
}

#[test]
fn copy_bomb_amplification_is_blocked_before_allocating() {
    // 25 chained copy ops would double a 10-element array 25 times (~335 million nodes).
    let mut doc = json!({
        "a": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    });
    let original = doc.clone();

    let mut patch = JsonPatch::new();
    for i in 0..25 {
        let key = format!("/k{i}");
        patch.op(PatchOp::copy("", key));
    }

    let limits = Limits::default().with_max_nodes(500);
    let err = patch
        .apply_with_limits(&mut doc, &limits)
        .expect_err("copy bomb must fail with limit error");

    assert!(
        matches!(
            err,
            Error::LimitExceeded(
                LimitError::NodesExceeded { .. }
                    | LimitError::DocumentBytesExceeded { .. }
                    | LimitError::DepthExceeded { .. }
            )
        ),
        "expected LimitExceeded, got {err:?}"
    );
    // Atomicity: document must be untouched.
    assert_eq!(doc, original);
}

#[test]
fn depth_limit_protects_diff_patch_merge_pointer_and_hash() {
    let limits = Limits::default().with_max_depth(8);
    let deep = nested_object(12);
    let shallow = json!({"a": 1});

    assert!(matches!(
        JsonDiff::with_limits::<&str>(&deep, &shallow, DiffOptions::NONE, &[], &limits),
        Err(Error::LimitExceeded(LimitError::DepthExceeded { limit: 8 }))
    ));

    let mut target = shallow.clone();
    assert!(matches!(
        JsonMergePatch::apply_with_limits(&mut target, &deep, &limits),
        Err(Error::LimitExceeded(LimitError::DepthExceeded { limit: 8 }))
    ));
    assert_eq!(target, shallow);

    let hasher = JsonHash::with_limits(DiffOptions::NONE, limits);
    assert!(matches!(
        hasher.xor_hash(&deep, ""),
        Err(Error::LimitExceeded(LimitError::DepthExceeded { limit: 8 }))
    ));

    let deep_pointer = "/a".repeat(12);
    let ptr_limits = Limits::default().with_max_pointer_segments(8);
    assert!(matches!(
        JsonPointer::split_path_with_limits(&deep_pointer, &ptr_limits),
        Err(JsonPointerError::LimitExceeded(
            LimitError::PointerSegmentsExceeded { count: 9, limit: 8 }
        ))
    ));
}

#[test]
fn document_bytes_limit_blocks_oversized_json_input() {
    let limits = Limits::default().with_max_document_bytes(64);
    let big = format!("{{\"s\":\"{}\"}}", "x".repeat(200));
    assert!(matches!(
        limits.parse_json_str(&big),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 64,
            ..
        }))
    ));
}

#[test]
fn patch_op_count_limit_enforced_on_import_and_apply() {
    let limits = Limits::default().with_max_patch_ops(3);
    let ops = json!([
        {"op": "add", "path": "/a", "value": 1},
        {"op": "add", "path": "/b", "value": 2},
        {"op": "add", "path": "/c", "value": 3},
        {"op": "add", "path": "/d", "value": 4}
    ]);
    assert!(matches!(
        JsonPatch::import_with_limits(&ops, &limits),
        Err(Error::LimitExceeded(LimitError::PatchOpsExceeded {
            count: 4,
            limit: 3
        }))
    ));

    // Also enforced on apply even if constructed programmatically.
    let mut patch = JsonPatch::new();
    for i in 0..4 {
        patch.op(PatchOp::add(format!("/k{i}"), json!(i)));
    }
    let mut doc = json!({});
    assert!(matches!(
        patch.apply_with_limits(&mut doc, &limits),
        Err(Error::LimitExceeded(LimitError::PatchOpsExceeded {
            count: 4,
            limit: 3
        }))
    ));
}

#[test]
fn patch_apply_is_atomic_on_error() {
    let mut doc = json!({"a": 1, "b": 2});
    let original = doc.clone();

    let mut patch = JsonPatch::new();
    patch
        .op(PatchOp::replace("/a", json!(99)))
        .op(PatchOp::add("/c", json!(3)))
        .op(PatchOp::test("/b", json!(999))); // fails on op #2

    let err = patch.apply(&mut doc).expect_err("test op should fail");
    assert!(matches!(err, Error::TestFailed { .. }));
    assert_eq!(doc, original, "document must roll back cleanly on failure");
}

#[test]
fn move_into_proper_descendant_rejected_per_rfc6902() {
    let mut doc = json!({"a": {"b": {"c": 1}}});
    let original = doc.clone();
    let mut patch = JsonPatch::new();
    patch.op(PatchOp::r#move("/a", "/a/b/d"));

    let err = patch.apply(&mut doc).expect_err("move into self child must fail");
    assert!(matches!(err, Error::Path { .. }));
    assert_eq!(doc, original);
}

#[test]
fn rfc6901_rejects_malformed_array_indices() {
    let doc = json!(["zero", "one", "two"]);
    for bad in ["/00", "/01", "/+1", "/-1", "/1e0", "/99999999999999999999999999"] {
        assert!(
            JsonPointer::get_by_pointer(&doc, bad).is_err(),
            "get_by_pointer should reject {bad}"
        );
        let mut copy = doc.clone();
        let segs = JsonPointer::split_path(bad).expect("valid pointer syntax");
        assert!(
            JsonPointer::add(&mut copy, &segs, json!("x"), PointerFlags::NONE).is_err(),
            "add should reject {bad}"
        );
        assert!(
            JsonPointer::remove(&mut copy, &segs, PointerFlags::NONE).is_err(),
            "remove should reject {bad}"
        );
    }
}

#[test]
fn rfc7396_non_object_target_with_empty_or_null_only_patch_becomes_empty_object() {
    let mut target1 = json!([1, 2]);
    JsonMergePatch::apply(&mut target1, &json!({})).expect("merge apply");
    assert_eq!(target1, json!({}));

    let mut target2 = json!([1, 2]);
    JsonMergePatch::apply(&mut target2, &json!({"a": null})).expect("merge apply");
    assert_eq!(target2, json!({}));
}

#[test]
fn value_replace_enforces_regex_size_and_amplification_limits() {
    // Huge regex pattern exceeds small size limit.
    let tiny_limits = Limits::default().with_max_regex_size(32);
    let err =
        JsonValueReplace::with_path_filter_and_limits(json!("a"), json!("b"), "[a-z0-9]{1000}", tiny_limits)
            .expect_err("oversized regex must fail");
    assert!(matches!(err, Error::InvalidRegex { .. }));

    // Replacement amplification bounded by max_nodes.
    let data = json!(["x", "x", "x", "x", "x"]);
    let big_replacement = json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    let node_limits = Limits::default().with_max_nodes(25);
    let mut replacer = JsonValueReplace::with_limits(json!("x"), big_replacement, node_limits);
    assert!(matches!(
        replacer.process(&data),
        Err(Error::LimitExceeded(LimitError::NodesExceeded { .. }))
    ));
}

#[test]
fn continue_on_error_still_aborts_on_limit_violation() {
    let mut doc = json!({"a": [1, 2, 3, 4, 5]});
    let mut patch = JsonPatch::new();
    for i in 0..20 {
        patch.op(PatchOp::copy("", format!("/k{i}")));
    }
    let limits = Limits::default().with_max_nodes(50);
    let errors = patch.apply_continue_on_error_with_limits(&mut doc, &limits);
    assert!(!errors.is_empty());
    assert!(matches!(errors.last(), Some(Error::LimitExceeded(_))));
}
