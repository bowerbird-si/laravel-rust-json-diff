//! Security and resource-limit regression tests for untrusted JSON documents, pointers, and patches.

use laravel_rust_json_diff_core::{
    DiffOptions, Error, HARD_MAX_DEPTH, JsonDiff, JsonHash, JsonMergePatch, JsonPatch, JsonPointer,
    JsonPointerError, JsonValueReplace, LimitError, Limits, PatchOp, PointerFlags,
};
use serde_json::{Value, json};

fn nested_object(depth: usize) -> Value {
    let mut v = json!(1);
    for _ in 0..depth {
        let mut map = serde_json::Map::with_capacity(1);
        map.insert("a".to_owned(), v);
        v = Value::Object(map);
    }
    v
}

#[test]
fn patch_test_distinguishes_empty_object_from_empty_array_and_rolls_back() {
    let mut doc = json!({"box": {}, "role": "user"});
    let original = doc.clone();

    let mut patch = JsonPatch::new();
    patch
        .op(PatchOp::test("/box", json!([])))
        .op(PatchOp::replace("/role", json!("admin")));

    let err = patch
        .apply(&mut doc)
        .expect_err("empty array must not satisfy empty object test guard");
    assert!(matches!(
        err,
        Error::TestFailed {
            actual_kind: "object",
            op_index: 0,
            ..
        }
    ));
    assert_eq!(doc, original);
}

#[test]
fn patch_test_follows_rfc6902_numeric_equality_without_i64_rounding() {
    let mut doc = json!({"count": 1, "big": 9_007_199_254_740_993_i64});

    // RFC 6902 §4.6: 1 and 1.0 are mathematically equal.
    let mut ok_patch = JsonPatch::new();
    ok_patch.op(PatchOp::test("/count", json!(1.0)));
    ok_patch
        .apply(&mut doc)
        .expect("1 and 1.0 are equal per RFC 6902");

    // 2^53 + 1 must NOT match 2^53 (9007199254740992.0) even though i64->f64 rounds them equal.
    let mut bad_patch = JsonPatch::new();
    bad_patch.op(PatchOp::test("/big", json!(9_007_199_254_740_992.0_f64)));
    assert!(matches!(bad_patch.apply(&mut doc), Err(Error::TestFailed { .. })));
}

#[test]
fn test_failure_redacts_document_values_and_bounds_continue_diagnostics() {
    let secret = "super-secret-token-value-12345";
    let mut doc = json!({"secret": secret});
    let mut patch = JsonPatch::new();
    patch.op(PatchOp::test("/secret", json!("wrong")));

    let err = patch.apply(&mut doc).expect_err("test should fail");
    let display = err.to_string();
    let debug = format!("{err:?}");
    assert!(!display.contains(secret), "Display must not leak secret");
    assert!(!debug.contains(secret), "Debug must not leak secret");

    // Continue mode must cap aggregate diagnostic bytes.
    let mut many_tests = JsonPatch::new();
    for _ in 0..50 {
        many_tests.op(PatchOp::test("/secret", json!("wrong")));
    }
    let tiny = Limits::default().with_max_document_bytes(400);
    let errs = many_tests.apply_continue_on_error_with_limits(&mut doc, &tiny);
    assert!(
        matches!(
            errs.last(),
            Some(Error::LimitExceeded(LimitError::DiagnosticsBudgetExceeded { .. }))
        ),
        "expected DiagnosticsBudgetExceeded, got {errs:?}"
    );
}

#[test]
fn copy_bomb_amplification_is_blocked_before_allocating() {
    let mut doc = json!({
        "a": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    });
    let original = doc.clone();

    let mut patch = JsonPatch::new();
    for i in 0..25 {
        patch.op(PatchOp::copy("", format!("/k{i}")));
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
    assert_eq!(doc, original);
}

#[test]
fn depth_limit_and_hard_ceiling_protect_all_entry_points() {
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

    // Even if a caller configures max_depth above HARD_MAX_DEPTH, HARD_MAX_DEPTH is enforced.
    let huge_limit = Limits::default().with_max_depth(10_000);
    assert_eq!(huge_limit.effective_max_depth(), HARD_MAX_DEPTH);
    let beyond_hard = nested_object(HARD_MAX_DEPTH + 10);
    assert!(matches!(
        huge_limit.validate_value(&beyond_hard),
        Err(LimitError::DepthExceeded {
            limit: HARD_MAX_DEPTH
        })
    ));

    // Direct pointer add with rejected deeply nested owned Value drops iteratively without panic.
    let mut dst = json!({});
    assert!(matches!(
        JsonPointer::add_with_limits(&mut dst, &["x"], beyond_hard, PointerFlags::NONE, &limits),
        Err(JsonPointerError::LimitExceeded(LimitError::DepthExceeded {
            limit: 8
        }))
    ));
    assert_eq!(dst, json!({}));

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
fn streaming_json_parser_and_escaped_byte_accounting() {
    let limits = Limits::default().with_max_nodes(5);
    let many_elems = "[1,2,3,4,5,6,7,8,9,10]";
    assert!(matches!(
        limits.parse_json_str(many_elems),
        Err(Error::LimitExceeded(LimitError::NodesExceeded { limit: 5, .. }))
    ));

    // Control characters escape as 6-byte `\u0001` sequences in JSON; byte accounting must count them.
    let control_str = "\u{0001}".repeat(20);
    let val = json!(control_str);
    let metrics = Limits::default().validate_value(&val).expect("valid default");
    assert_eq!(metrics.estimated_bytes, 2 + 20 * 6);
    assert!(matches!(
        Limits::default().with_max_document_bytes(60).validate_value(&val),
        Err(LimitError::DocumentBytesExceeded { limit: 60, .. })
    ));
}

#[test]
fn patch_op_count_limit_enforced_on_import_apply_and_diff() {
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

    // Generated patches from JsonDiff also obey max_patch_ops.
    let orig = json!({"a": 1, "b": 2, "c": 3, "d": 4});
    let next = json!({"a": 10, "b": 20, "c": 30, "d": 40});
    assert!(matches!(
        JsonDiff::with_limits::<&str>(&orig, &next, DiffOptions::NONE, &[], &limits),
        Err(Error::LimitExceeded(LimitError::PatchOpsExceeded {
            limit: 3,
            ..
        }))
    ));
}

#[test]
fn diff_and_hash_enforce_retained_bytes_and_work_budgets() {
    // Diff skip_paths budget
    let tiny = Limits::default().with_max_document_bytes(64);
    let long_skip = format!("/{}", "a".repeat(100));
    assert!(matches!(
        JsonDiff::with_limits(&json!({}), &json!({}), DiffOptions::NONE, &[long_skip], &tiny),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 64,
            ..
        }))
    ));

    // JsonHash starting path prefix budget
    let hasher = JsonHash::with_limits(DiffOptions::NONE, tiny);
    let long_prefix = format!("/{}", "p".repeat(100));
    assert!(matches!(
        hasher.xor_hash(&json!({"a": 1}), &long_prefix),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 64,
            ..
        }))
    ));

    // Work budget enforced during diff rearrangement
    let work_limits = Limits::default().with_max_work_steps(10);
    let a = json!([{"id": 1}, {"id": 2}, {"id": 3}, {"id": 4}, {"id": 5}]);
    let b = json!([{"id": 5}, {"id": 4}, {"id": 3}, {"id": 2}, {"id": 1}]);
    assert!(matches!(
        JsonDiff::with_limits::<&str>(&a, &b, DiffOptions::REARRANGE_ARRAYS, &[], &work_limits),
        Err(Error::LimitExceeded(LimitError::WorkBudgetExceeded {
            limit: 10,
            ..
        }))
    ));
}

#[test]
fn patch_apply_is_atomic_and_replace_preserves_key_order() {
    let mut doc = json!({"first": 1, "second": 2, "third": 3});
    let mut replace_patch = JsonPatch::new();
    replace_patch.op(PatchOp::replace("/second", json!(20)));
    replace_patch.apply(&mut doc).expect("replace succeeds");
    assert_eq!(
        serde_json::to_string(&doc).expect("serialize"),
        r#"{"first":1,"second":20,"third":3}"#,
        "replace must preserve object key order"
    );

    let snapshot = doc.clone();
    let mut failing = JsonPatch::new();
    failing
        .op(PatchOp::replace("/first", json!(99)))
        .op(PatchOp::test("/third", json!(999)));
    assert!(matches!(failing.apply(&mut doc), Err(Error::TestFailed { .. })));
    assert_eq!(doc, snapshot);
}

#[test]
fn continue_on_error_is_transactional_per_op_on_limit_and_pointer_errors() {
    // Op 0 succeeds; Op 1 attempts a copy that exceeds max_document_bytes;
    // document must retain Op 0 and MUST NOT contain Op 1's over-limit write.
    let mut doc = json!({"a": "01234567890123456789"});
    let mut patch = JsonPatch::new();
    patch
        .op(PatchOp::add("/ok", json!(1)))
        .op(PatchOp::copy("/a", "/too_big"))
        .op(PatchOp::add("/after", json!(2)));

    let limits = Limits::default().with_max_document_bytes(45);
    let errors = patch.apply_continue_on_error_with_limits(&mut doc, &limits);
    assert_eq!(errors.len(), 1);
    assert!(matches!(
        errors[0],
        Error::LimitExceeded(LimitError::DocumentBytesExceeded { .. })
    ));
    assert_eq!(doc, json!({"a": "01234567890123456789", "ok": 1}));

    // Non-terminal `-` must fail without pushing `null` onto the array.
    let mut arr_doc = json!({"arr": [1]});
    let mut bad_dash = JsonPatch::new();
    bad_dash.op(PatchOp::add("/arr/-/x", json!(2)));
    let errs = bad_dash.apply_continue_on_error(&mut arr_doc);
    assert_eq!(errs.len(), 1);
    assert_eq!(arr_doc, json!({"arr": [1]}));
}

#[test]
fn direct_pointer_add_enforces_aggregate_bytes_and_allows_in_budget_overwrite() {
    let limits = Limits::default().with_max_document_bytes(40);
    let mut doc = json!({"a": "01234567890123456789"});

    // Adding a second key would exceed 40 bytes -> must fail and leave doc unmodified.
    assert!(matches!(
        JsonPointer::add_with_limits(
            &mut doc,
            &["b"],
            json!("01234567890123456789"),
            PointerFlags::NONE,
            &limits,
        ),
        Err(JsonPointerError::LimitExceeded(
            LimitError::DocumentBytesExceeded { limit: 40, .. }
        ))
    ));
    assert_eq!(doc, json!({"a": "01234567890123456789"}));

    // Overwriting `"a"` with a same-sized string keeps total bytes <= 40 -> must succeed!
    JsonPointer::add_with_limits(
        &mut doc,
        &["a"],
        json!("abcdefghij0123456789"),
        PointerFlags::NONE,
        &limits,
    )
    .expect("in-budget overwrite must succeed");
    assert_eq!(doc, json!({"a": "abcdefghij0123456789"}));
}

#[test]
fn move_into_proper_descendant_and_root_remove_rejected() {
    let mut doc = json!({"a": {"b": {"c": 1}}});
    let original = doc.clone();
    let mut patch = JsonPatch::new();
    patch.op(PatchOp::r#move("/a", "/a/b/d"));
    assert!(matches!(patch.apply(&mut doc), Err(Error::Path { .. })));
    assert_eq!(doc, original);

    assert!(matches!(
        JsonPointer::remove(&mut doc, &[] as &[&str], PointerFlags::NONE),
        Err(JsonPointerError::CannotRemoveRoot)
    ));
    let mut root_rm = JsonPatch::new();
    root_rm.op(PatchOp::remove(""));
    assert!(matches!(root_rm.apply(&mut doc), Err(Error::Path { .. })));
    assert_eq!(doc, original);
}

#[test]
fn rfc6901_strict_escapes_percent_decoding_and_array_indices() {
    // Malformed tilde escapes rejected
    assert!(matches!(
        JsonPointer::split_path("/a~2b"),
        Err(JsonPointerError::InvalidEscape { .. })
    ));
    assert!(matches!(
        JsonPointer::split_path("/a~"),
        Err(JsonPointerError::InvalidEscape { .. })
    ));

    // Malformed percent-encoding and invalid UTF-8 rejected in URI fragments
    assert!(matches!(
        JsonPointer::split_path("#/a%ZZ"),
        Err(JsonPointerError::InvalidPercentEncoding { .. })
    ));
    assert!(matches!(
        JsonPointer::split_path("#/%FF"),
        Err(JsonPointerError::InvalidUtf8 { .. })
    ));

    // Literal `+` preserved in RFC 6901 §6 URI fragments
    assert_eq!(
        JsonPointer::split_path("#/a+b").expect("valid fragment"),
        vec!["a+b"]
    );

    // Default RFC 6902 JsonPatch rejects URI fragment pointers unless opted in
    let mut doc = json!({"a": 1});
    let mut frag_patch = JsonPatch::new();
    frag_patch.op(PatchOp::replace("#/a", json!(2)));
    assert!(matches!(frag_patch.apply(&mut doc), Err(Error::Path { .. })));

    // Empty array MUST NOT coerce to object for signed/leading-zero/overflowing array indices
    for bad in ["/00", "/01", "/+1", "/-1", "/1e0", "/99999999999999999999999999"] {
        let mut empty = json!([]);
        let segs = JsonPointer::split_path(bad).expect("valid pointer syntax");
        assert!(
            JsonPointer::add(&mut empty, &segs, json!("x"), PointerFlags::NONE).is_err(),
            "empty array must reject invalid numeric index {bad}"
        );
        assert_eq!(empty, json!([]));
    }
}

#[test]
fn rfc7396_edge_cases_and_unrepresentable_null_addition() {
    let mut target1 = json!([1, 2]);
    JsonMergePatch::apply(&mut target1, &json!({})).expect("merge apply");
    assert_eq!(target1, json!({}));

    let mut target2 = json!([1, 2]);
    JsonMergePatch::apply(&mut target2, &json!({"a": null})).expect("merge apply");
    assert_eq!(target2, json!({}));

    // Unchanged scalar/array round-trip preserves value rather than returning `{}`
    let m = JsonMergePatch::diff(&json!(42), &json!(42)).expect("scalar merge diff");
    assert_eq!(m, json!(42));
    let mut num = json!(42);
    JsonMergePatch::apply(&mut num, &m).expect("scalar merge apply");
    assert_eq!(num, json!(42));

    // Adding a brand-new `null` object member is unrepresentable in RFC 7396
    let err = JsonMergePatch::diff(&json!({}), &json!({"a": null}))
        .expect_err("new null member is unrepresentable in RFC 7396");
    assert!(matches!(err, Error::UnrepresentableMergePatch { .. }));
}

#[test]
fn value_replace_enforces_pre_clone_bytes_depth_regex_and_stages_paths() {
    // Raw pattern length capped BEFORE invoking regex compiler
    let tiny_regex = Limits::default().with_max_regex_size(16);
    let err =
        JsonValueReplace::with_path_filter_and_limits(json!("a"), json!("b"), &"a".repeat(64), tiny_regex)
            .expect_err("oversized pattern source must fail");
    assert!(matches!(err, Error::InvalidRegex { .. }));

    // Does not confuse `{}` with `[]`
    let mut empty_obj_replacer = JsonValueReplace::new(json!({}), json!({"replaced": true}));
    let out = empty_obj_replacer
        .process(&json!({"arr": [], "obj": {}}))
        .expect("process");
    assert_eq!(out, json!({"arr": [], "obj": {"replaced": true}}));
    assert_eq!(empty_obj_replacer.affected_paths(), ["/obj"]);

    // Large string replacement (1 node per copy!) hits byte budget BEFORE cloning all copies
    // and leaves `affected_paths` untouched on error!
    let data = json!(["x", "x", "x", "x", "x"]);
    let big_str = json!("z".repeat(40));
    let byte_limits = Limits::default().with_max_document_bytes(120);
    let mut replacer = JsonValueReplace::with_limits(json!("x"), big_str, byte_limits);
    assert!(matches!(
        replacer.process(&data),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 120,
            ..
        }))
    ));
    assert!(
        replacer.affected_paths().is_empty(),
        "failed process must not leak partial affected_paths"
    );

    // Combined depth enforced before cloning
    let depth_limits = Limits::default().with_max_depth(3);
    let deep_replacement = json!({"k1": {"k2": {"k3": 1}}}); // depth 3
    let mut depth_replacer = JsonValueReplace::with_limits(json!("x"), deep_replacement, depth_limits);
    assert!(matches!(
        depth_replacer.process(&json!({"a": "x"})),
        Err(Error::LimitExceeded(LimitError::DepthExceeded { limit: 3 }))
    ));

    // Strict scalar equality: `1` does NOT match `1.0`, while `{}` does NOT match `[]`.
    let mut strict_replacer = JsonValueReplace::new(json!(1), json!(99));
    let strict_out = strict_replacer
        .process(&json!({"int": 1, "float": 1.0}))
        .expect("strict scalar replace");
    assert_eq!(strict_out, json!({"int": 99, "float": 1.0}));
    assert_eq!(strict_replacer.affected_paths(), ["/int"]);
}

#[test]
fn continue_mode_remove_and_move_never_lose_data_on_failure() {
    // Removing /0 from [1, 2] with a 1-step work budget must return WorkBudgetExceeded and leave [1, 2].
    let mut arr = json!([1, 2]);
    let mut rm_patch = JsonPatch::new();
    rm_patch.op(PatchOp::remove("/0"));
    let tiny_work = Limits::default().with_max_work_steps(1);
    let errs = rm_patch.apply_continue_on_error_with_limits(&mut arr, &tiny_work);
    assert_eq!(errs.len(), 1);
    assert!(matches!(
        errs[0],
        Error::LimitExceeded(LimitError::WorkBudgetExceeded { .. })
    ));
    assert_eq!(
        arr,
        json!([1, 2]),
        "failed remove in continue mode must not delete data"
    );

    // Moving a member to a much longer key that exceeds max_document_bytes must restore/preserve source!
    let mut obj = json!({"a": 1});
    let mut mv_patch = JsonPatch::new();
    mv_patch.op(PatchOp::r#move("/a", "/very_long_destination_key_name"));
    let tight_bytes = Limits::default().with_max_document_bytes(16);
    let mv_errs = mv_patch.apply_continue_on_error_with_limits(&mut obj, &tight_bytes);
    assert_eq!(mv_errs.len(), 1);
    assert!(matches!(
        mv_errs[0],
        Error::LimitExceeded(LimitError::DocumentBytesExceeded { .. })
    ));
    assert_eq!(
        obj,
        json!({"a": 1}),
        "failed move in continue mode must not drop the source key"
    );

    // Self-move on a wide subtree is a validated no-op that does NOT measure the subtree.
    let mut wide = json!({"big": (0..100).collect::<Vec<_>>()});
    let mut self_mv = JsonPatch::new();
    self_mv.op(PatchOp::r#move("/big", "/big"));
    let self_limits = Limits::default().with_max_work_steps(2);
    self_mv
        .apply_with_limits(&mut wide, &self_limits)
        .expect("self-move must not measure source subtree");
}

#[test]
fn merge_patch_rejects_nested_and_type_transition_null_members_consistently() {
    // Nested null inside newly introduced object: {} -> {"a": {"b": null}}
    let err = JsonMergePatch::diff(&json!({}), &json!({"a": {"b": null}}))
        .expect_err("nested null member inside new object is unrepresentable");
    assert!(matches!(err, Error::UnrepresentableMergePatch { ref path } if path == "/a/b"));

    let diff = JsonDiff::new(&json!({}), &json!({"a": {"b": null}}), DiffOptions::NONE).expect("diff");
    assert!(
        diff.merge_patch().is_none(),
        "JsonDiff::merge_patch() must not return a lossy patch"
    );
    assert_eq!(diff.unrepresentable_merge_path(), Some("/a/b"));

    // Scalar/array replaced by object containing a null member
    let err_scalar = JsonMergePatch::diff(&json!(1), &json!({"k": null}))
        .expect_err("scalar -> object with null is unrepresentable");
    assert!(matches!(err_scalar, Error::UnrepresentableMergePatch { ref path } if path == "/k"));

    let err_arr = JsonMergePatch::diff(&json!([1]), &json!({"nested": {"x": null}}))
        .expect_err("array -> nested object with null is unrepresentable");
    assert!(matches!(err_arr, Error::UnrepresentableMergePatch { ref path } if path == "/nested/x"));

    // Null inside an array IS representable because RFC 7396 replaces arrays wholesale.
    let mp = JsonMergePatch::diff(&json!({}), &json!({"arr": [null, {"x": null}]}))
        .expect("array containing null is representable");
    let mut applied = json!({});
    JsonMergePatch::apply(&mut applied, &mp).expect("apply");
    assert_eq!(applied, json!({"arr": [null, {"x": null}]}));
}

#[test]
fn copy_root_credit_null_conversion_and_diff_retained_budget_are_exact() {
    // Copying /a onto root "" must credit the displaced root so an in-budget root overwrite succeeds!
    let mut doc = json!({"a": "hello", "b": "world"}); // 27 bytes
    let mut copy_root = JsonPatch::new();
    copy_root.op(PatchOp::copy("/a", ""));
    let tight = Limits::default().with_max_document_bytes(30);
    copy_root
        .apply_with_limits(&mut doc, &tight)
        .expect("root overwrite must credit displaced root");
    assert_eq!(doc, json!("hello"));

    // Copying to a long key must fail BEFORE cloning/writing when destination key pushes over budget.
    let mut doc2 = json!({"a": "hello"}); // 13 bytes
    let mut copy_long = JsonPatch::new();
    copy_long.op(PatchOp::copy("/a", "/extremely_long_key_name"));
    assert!(matches!(
        copy_long.apply_with_limits(&mut doc2, &Limits::default().with_max_document_bytes(24)),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded { .. }))
    ));
    assert_eq!(doc2, json!({"a": "hello"}));

    // Direct recursive pointer add converting `null` -> `{"a":1}` (exactly 7 bytes) must not
    // double-count the displaced `null` (4 bytes).
    let mut holder = Value::Null;
    JsonPointer::add_with_limits(
        &mut holder,
        &["a"],
        json!(1),
        PointerFlags::RECURSIVE_KEY_CREATION,
        &Limits::default().with_max_document_bytes(7),
    )
    .expect("exact 7-byte null-to-object conversion must fit in 7-byte budget");
    assert_eq!(holder, json!({"a": 1}));

    // Diff retained-byte budget accounts for `rearranged` + `added`/`merge_patch` copies!
    let mut big_obj = serde_json::Map::new();
    big_obj.insert("k".to_owned(), json!("x".repeat(88))); // ~96 bytes
    let big_val = Value::Object(big_obj);
    let diff_budget = Limits::default().with_max_document_bytes(128);
    assert!(matches!(
        JsonDiff::with_limits::<&str>(&json!({}), &big_val, DiffOptions::NONE, &[], &diff_budget),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 128,
            ..
        }))
    ));
}

#[test]
fn deep_owned_patch_op_and_replacer_clone_export_and_drop_without_stack_overflow() {
    let deep = nested_object(5_000);
    let op = PatchOp::add("/a", deep);
    let cloned_op = op.clone();
    let exported = cloned_op.to_value();
    let mut patch = JsonPatch::new();
    patch.op(cloned_op);
    let exported_patch = patch.export();
    assert!(exported.is_object());
    assert!(exported_patch.is_array());
    // Drop deep values iteratively without overflowing the stack.
    drop(op);
    drop(patch);
    drop_deep_value(exported);
    drop_deep_value(exported_patch);

    let replacer = JsonValueReplace::new(nested_object(5_000), nested_object(5_000));
    let cloned_replacer = replacer.clone();
    drop(cloned_replacer);
    drop(replacer);
}

fn drop_deep_value(root: Value) {
    let mut stack = vec![root];
    while let Some(v) = stack.pop() {
        match v {
            Value::Array(arr) => stack.extend(arr),
            Value::Object(map) => {
                for (_, child) in map {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}
