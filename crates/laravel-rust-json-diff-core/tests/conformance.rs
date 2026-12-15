//! PHP parity conformance test suite against generated `swaggest/json-diff` fixtures.
#![allow(clippy::expect_used)]

use laravel_rust_json_diff_core::{
    DiffOptions, Error, JsonDiff, JsonHash, JsonMergePatch, JsonPatch, JsonPointer, JsonPointerError,
    JsonValueReplace, Limits, PatchFlags, PatchOp, PathField, PointerFlags,
};
use serde_json::{Value, json};
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/fixtures")
        .join(name)
}

fn load_fixture(name: &str) -> Value {
    let path = fixture_path(name);
    let raw = std::fs::read_to_string(&path).expect("fixture file should exist");
    serde_json::from_str(&raw).expect("fixture file should parse as JSON")
}

fn parse_diff_options(arr: &Value) -> DiffOptions {
    let mut opts = DiffOptions::NONE;
    if let Some(items) = arr.as_array() {
        for item in items {
            match item.as_str().expect("option should be string") {
                "rearrange_arrays" => opts |= DiffOptions::REARRANGE_ARRAYS,
                "stop_on_diff" => opts |= DiffOptions::STOP_ON_DIFF,
                "json_uri_fragment_id" => opts |= DiffOptions::JSON_URI_FRAGMENT_ID,
                "skip_json_patch" => opts |= DiffOptions::SKIP_JSON_PATCH,
                "skip_json_merge_patch" => opts |= DiffOptions::SKIP_JSON_MERGE_PATCH,
                "tolerate_associative_arrays" => opts |= DiffOptions::TOLERATE_ASSOCIATIVE_ARRAYS,
                "collect_modified_diff" => opts |= DiffOptions::COLLECT_MODIFIED_DIFF,
                "skip_test_ops" => opts |= DiffOptions::SKIP_TEST_OPS,
                other => panic!("unknown diff option in fixture: {other}"),
            }
        }
    }
    opts
}

fn parse_patch_flags(arr: &Value) -> PatchFlags {
    let mut flags = PatchFlags::NONE;
    if let Some(items) = arr.as_array() {
        for item in items {
            match item.as_str().expect("flag should be string") {
                "strict_mode" => flags |= PatchFlags::STRICT_MODE,
                "tolerate_associative_arrays" => flags |= PatchFlags::TOLERATE_ASSOCIATIVE_ARRAYS,
                other => panic!("unknown patch flag in fixture: {other}"),
            }
        }
    }
    flags
}

fn parse_pointer_flags(arr: &Value) -> PointerFlags {
    let mut flags = PointerFlags::NONE;
    if let Some(items) = arr.as_array() {
        for item in items {
            match item.as_str().expect("flag should be string") {
                "recursive_key_creation" => flags |= PointerFlags::RECURSIVE_KEY_CREATION,
                "strict_mode" => flags |= PointerFlags::STRICT_MODE,
                "skip_if_isset" => flags |= PointerFlags::SKIP_IF_ISSET,
                "tolerate_associative_arrays" => flags |= PointerFlags::TOLERATE_ASSOCIATIVE_ARRAYS,
                other => panic!("unknown pointer flag in fixture: {other}"),
            }
        }
    }
    flags
}

fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::MissingField { .. } => "missing_field",
        Error::InvalidFieldType { .. } => "invalid_field_type",
        Error::UnknownOperation { .. } => "unknown_operation",
        Error::TestFailed { .. } => "test_failed",
        Error::Path { .. } => "path_error",
        Error::Pointer(_) => "pointer_error",
        Error::InvalidOperation { .. } => "diff_error",
        _ => "other",
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Normalize PHP's sparse integer-keyed object representation of a shrunken rearranged array
/// (for example `{"1": ..., "2": ...}`) back to its dense JSON array when the input was an array.
fn normalize_php_rearranged(new_input: &Value, php_rearranged: &Value) -> Value {
    match (new_input, php_rearranged) {
        (Value::Array(_), Value::Object(map)) if !map.is_empty() => {
            let mut entries: Vec<(usize, Value)> = Vec::new();
            let mut all_int = true;
            for (k, v) in map {
                if let Ok(idx) = k.parse::<usize>() {
                    entries.push((idx, v.clone()));
                } else {
                    all_int = false;
                    break;
                }
            }
            if all_int {
                entries.sort_by_key(|(idx, _)| *idx);
                return Value::Array(entries.into_iter().map(|(_, v)| v).collect());
            }
            php_rearranged.clone()
        }
        (Value::Object(new_map), Value::Object(php_map)) => {
            let mut out = serde_json::Map::with_capacity(php_map.len());
            for (k, v) in php_map {
                let normalized = match new_map.get(k) {
                    Some(new_child) => normalize_php_rearranged(new_child, v),
                    None => v.clone(),
                };
                out.insert(k.clone(), normalized);
            }
            Value::Object(out)
        }
        _ => php_rearranged.clone(),
    }
}

#[test]
fn diff_fixtures_match_php() {
    let suite = load_fixture("diff.json");
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let original = &case["original"];
        let new = &case["new"];
        let options = parse_diff_options(&case["options"]);
        let skip_paths: Vec<String> = case["skip_paths"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| v.as_str().expect("skip path string").to_owned())
                    .collect()
            })
            .unwrap_or_default();

        let diff = JsonDiff::with_skip_paths(original, new, options, &skip_paths)
            .unwrap_or_else(|e| panic!("case {id}: JsonDiff failed: {e}"));

        let exp = &case["expected"];

        // Deliberate RFC / safety divergences documented in parity.toml and README:
        // 1. Object <-> Array transitions emit whole-value replacement (fixing PHP's corrupt
        //    key-by-key patch that turns arrays into objects).
        if matches!(
            id,
            "diff-empty-array-to-object" | "diff-object-to-array-and-array-to-object"
        ) {
            let patch = diff.patch().expect("patch should exist");
            let mut applied = original.clone();
            patch
                .apply(&mut applied)
                .unwrap_or_else(|e| panic!("case {id}: whole-value patch apply failed: {e}"));
            assert_eq!(&applied, new, "case {id}: applied patch must match new");
            assert_eq!(diff.rearranged(), new, "case {id}: rearranged");
            let mut merged = original.clone();
            JsonMergePatch::apply(&mut merged, diff.merge_patch().expect("merge patch"))
                .unwrap_or_else(|e| panic!("case {id}: merge patch failed: {e}"));
            assert_eq!(&merged, new, "case {id}: merge patch must match new");
            continue;
        }

        assert_eq!(
            diff.diff_cnt(),
            exp["diff_cnt"].as_u64().expect("diff_cnt") as usize,
            "case {id}: diff_cnt"
        );
        assert_eq!(
            diff.added_cnt(),
            exp["added_cnt"].as_u64().expect("added_cnt") as usize,
            "case {id}: added_cnt"
        );
        assert_eq!(
            diff.removed_cnt(),
            exp["removed_cnt"].as_u64().expect("removed_cnt") as usize,
            "case {id}: removed_cnt"
        );
        assert_eq!(
            diff.modified_cnt(),
            exp["modified_cnt"].as_u64().expect("modified_cnt") as usize,
            "case {id}: modified_cnt"
        );

        let to_vec = |v: &Value| -> Vec<String> {
            v.as_array()
                .expect("string array")
                .iter()
                .map(|x| x.as_str().expect("str").to_owned())
                .collect()
        };

        // 2. URI fragment space encoding follows RFC 6901 §6 / RFC 3986 (`%20` instead of PHP `+`).
        let normalize_uri = |paths: Vec<String>| -> Vec<String> {
            if options.contains(DiffOptions::JSON_URI_FRAGMENT_ID) {
                paths.into_iter().map(|p| p.replace('+', "%20")).collect()
            } else {
                paths
            }
        };

        assert_eq!(
            diff.added_paths(),
            normalize_uri(to_vec(&exp["added_paths"])).as_slice(),
            "case {id}: added_paths"
        );
        assert_eq!(
            diff.removed_paths(),
            normalize_uri(to_vec(&exp["removed_paths"])).as_slice(),
            "case {id}: removed_paths"
        );
        assert_eq!(
            diff.modified_paths(),
            normalize_uri(to_vec(&exp["modified_paths"])).as_slice(),
            "case {id}: modified_paths"
        );

        let opt_val = |v: Option<&Value>| -> Value { v.cloned().unwrap_or(Value::Null) };
        assert_eq!(opt_val(diff.added()), exp["added"], "case {id}: added");
        assert_eq!(opt_val(diff.removed()), exp["removed"], "case {id}: removed");
        assert_eq!(
            opt_val(diff.modified_original()),
            exp["modified_original"],
            "case {id}: modified_original"
        );
        assert_eq!(
            opt_val(diff.modified_new()),
            exp["modified_new"],
            "case {id}: modified_new"
        );

        let mod_diff_json: Value = Value::Array(
            diff.modified_diff()
                .iter()
                .map(|m| {
                    json!({
                        "path": m.path,
                        "original": m.original,
                        "new": m.new,
                    })
                })
                .collect(),
        );
        assert_eq!(mod_diff_json, exp["modified_diff"], "case {id}: modified_diff");

        let expected_rearranged = normalize_php_rearranged(new, &exp["rearranged"]);
        assert_eq!(
            diff.rearranged(),
            &expected_rearranged,
            "case {id}: rearranged value"
        );

        if expected_rearranged == exp["rearranged"] {
            let actual_rearranged_json =
                serde_json::to_string(diff.rearranged()).expect("serialize rearranged");
            let expected_rearranged_json = exp["rearranged_json"].as_str().expect("rearranged_json");
            assert_eq!(
                actual_rearranged_json, expected_rearranged_json,
                "case {id}: rearranged key order JSON"
            );
        }

        // Compare patch (normalizing PHP `+` -> `%20` for URI fragment paths)
        let actual_patch = diff.patch().map(JsonPatch::export).unwrap_or(Value::Null);
        let expected_patch = if options.contains(DiffOptions::JSON_URI_FRAGMENT_ID) {
            let s = serde_json::to_string(&exp["patch"]).expect("ser");
            serde_json::from_str(&s.replace('+', "%20")).expect("de")
        } else {
            exp["patch"].clone()
        };
        assert_eq!(actual_patch, expected_patch, "case {id}: patch");

        // 3. SKIP_JSON_MERGE_PATCH returns None (not PHP's `{}` fallback); STOP_ON_DIFF returns None;
        //    unchanged non-object root returns `new` so RFC 7396 round-trip preserves arrays/scalars.
        if options.contains(DiffOptions::SKIP_JSON_MERGE_PATCH) || options.contains(DiffOptions::STOP_ON_DIFF)
        {
            assert!(
                diff.merge_patch().is_none(),
                "case {id}: merge_patch should be None"
            );
        } else if diff.diff_cnt() == 0 && !new.is_object() {
            assert_eq!(
                diff.merge_patch(),
                Some(new),
                "case {id}: unchanged non-object merge_patch preserves value"
            );
        } else {
            let expected_merge_patch = normalize_php_rearranged(new, &exp["merge_patch"]);
            assert_eq!(
                opt_val(diff.merge_patch()),
                expected_merge_patch,
                "case {id}: merge_patch"
            );
        }

        if let Some(expected_applied) = exp.get("patch_applied") {
            let patch = diff.patch().expect("patch should be present");
            let mut doc = original.clone();
            patch
                .apply(&mut doc)
                .unwrap_or_else(|e| panic!("case {id}: roundtrip patch apply failed: {e}"));
            assert_eq!(&doc, expected_applied, "case {id}: patch_applied");
        }
    }
}

fn run_patch_suite(filename: &str) {
    let suite = load_fixture(filename);
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let doc_in = &case["doc"];
        let patch_val = &case["patch"];
        let flags = parse_patch_flags(&case["flags"]);
        let stop_on_error = case["stop_on_error"].as_bool().unwrap_or(true);
        let exp = &case["expected"];
        let expect_ok = exp["ok"].as_bool().expect("expected.ok");

        match JsonPatch::import(patch_val) {
            Err(err) => {
                assert!(!expect_ok, "case {id}: unexpected import error: {err}");
                let exp_kind = exp["error"]["kind"].as_str().expect("error kind");
                assert_eq!(
                    error_kind(&err),
                    exp_kind,
                    "case {id}: import error kind (got {err:?})"
                );
            }
            Ok(mut patch) => {
                patch.set_flags(flags);
                let mut doc = doc_in.clone();

                if stop_on_error {
                    match patch.apply(&mut doc) {
                        Ok(()) => {
                            assert!(expect_ok, "case {id}: expected error, got Ok");
                            assert_eq!(doc, exp["doc"], "case {id}: patched doc");
                            assert_eq!(patch.export(), exp["exported"], "case {id}: exported patch");
                            // Verify direct serde::Serialize matches export().
                            assert_eq!(
                                serde_json::to_value(&patch).expect("serialize JsonPatch"),
                                exp["exported"],
                                "case {id}: serde Serialize output"
                            );
                        }
                        Err(err) => {
                            assert!(!expect_ok, "case {id}: unexpected apply error: {err}");
                            let exp_kind = exp["error"]["kind"].as_str().expect("error kind");
                            assert_eq!(
                                error_kind(&err),
                                exp_kind,
                                "case {id}: apply error kind (got {err:?})"
                            );
                            if let Error::Path { field, op_index, .. } = &err {
                                if let Some(ef) = exp["error"]["field"].as_str() {
                                    assert_eq!(field.as_str(), ef, "case {id}: error field");
                                }
                                if let Some(ei) = exp["error"]["op_index"].as_u64() {
                                    assert_eq!(*op_index, ei as usize, "case {id}: error op_index");
                                }
                            }
                            assert_eq!(
                                &doc, doc_in,
                                "case {id}: doc must remain unmodified on stop_on_error failure"
                            );
                        }
                    }
                } else {
                    let errors = patch.apply_continue_on_error(&mut doc);
                    assert!(expect_ok, "case {id}: continue_on_error should finish");
                    assert_eq!(doc, exp["doc"], "case {id}: continue_on_error doc");
                    let exp_errors = exp["errors"].as_array().expect("expected errors");
                    assert_eq!(
                        errors.len(),
                        exp_errors.len(),
                        "case {id}: continue_on_error count"
                    );
                    for (idx, (err, exp_err)) in errors.iter().zip(exp_errors.iter()).enumerate() {
                        let exp_kind = exp_err["kind"].as_str().expect("kind");
                        assert_eq!(
                            error_kind(err),
                            exp_kind,
                            "case {id}: error[{idx}] kind (got {err:?})"
                        );
                        if let Error::Path { field, op_index, .. } = err {
                            if let Some(ef) = exp_err["field"].as_str() {
                                assert_eq!(field.as_str(), ef, "case {id}: error[{idx}] field");
                            }
                            if let Some(ei) = exp_err["op_index"].as_u64() {
                                assert_eq!(*op_index, ei as usize, "case {id}: error[{idx}] op_index");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn patch_fixtures_match_php() {
    run_patch_suite("patch.json");
}

#[test]
fn rfc6902_example_vectors_match_php() {
    run_patch_suite("rfc6902-examples.json");
}

#[test]
fn rfc7396_example_vectors_match_php() {
    let suite = load_fixture("rfc7396-examples.json");
    let cases = suite["cases"].as_array().expect("cases array");
    assert_eq!(cases.len(), 16);

    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let mut doc = case["doc"].clone();
        let patch = &case["patch"];
        let exp = &case["expected"];

        JsonMergePatch::apply(&mut doc, patch).unwrap_or_else(|e| panic!("case {id}: apply failed: {e}"));
        assert_eq!(doc, exp["doc"], "case {id}: merge patch apply result");

        let generated = JsonMergePatch::diff(&case["doc"], &doc)
            .unwrap_or_else(|e| panic!("case {id}: diff failed: {e}"));
        assert_eq!(
            generated, exp["generated_merge_patch"],
            "case {id}: generated merge patch"
        );

        let mut roundtrip = case["doc"].clone();
        JsonMergePatch::apply(&mut roundtrip, &generated)
            .unwrap_or_else(|e| panic!("case {id}: roundtrip apply failed: {e}"));
        assert_eq!(roundtrip, exp["roundtrip_doc"], "case {id}: roundtrip doc");
    }
}

#[test]
fn pointer_fixtures_match_php() {
    let suite = load_fixture("pointer.json");
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let op = case["op"].as_str().expect("op");
        let exp = &case["expected"];

        match op {
            "escape_segment" => {
                let key = case["key"].as_str().expect("key");
                let uri = case["uri_fragment"].as_bool().expect("uri_fragment");
                let php_expected = exp["result"].as_str().expect("result");
                // Verify PHP-compatible form encoding matches PHP verbatim.
                assert_eq!(
                    JsonPointer::escape_segment_php_compat(key, uri),
                    php_expected,
                    "case {id}: php compat"
                );
                // Verify default RFC 6901 §6 encoding uses `%20` for space.
                let rfc_expected = if uri {
                    php_expected.replace('+', "%20")
                } else {
                    php_expected.to_owned()
                };
                assert_eq!(
                    JsonPointer::escape_segment(key, uri),
                    rfc_expected,
                    "case {id}: rfc6901"
                );
            }
            "build_path" => {
                let segments: Vec<String> = case["segments"]
                    .as_array()
                    .expect("segments")
                    .iter()
                    .map(|v| v.as_str().expect("seg").to_owned())
                    .collect();
                let uri = case["uri_fragment"].as_bool().expect("uri_fragment");
                let actual = JsonPointer::build_path(&segments, uri);
                assert_eq!(actual, exp["result"].as_str().expect("result"), "case {id}");
            }
            "split_path" => {
                let path = case["path"].as_str().expect("path");
                let expect_ok = exp["ok"].as_bool().expect("ok");
                match JsonPointer::split_path(path) {
                    Ok(segs) => {
                        assert!(expect_ok, "case {id}: expected error, got {segs:?}");
                        let exp_segs: Vec<String> = exp["segments"]
                            .as_array()
                            .expect("segments")
                            .iter()
                            .map(|v| v.as_str().expect("seg").to_owned())
                            .collect();
                        assert_eq!(segs, exp_segs, "case {id}");
                    }
                    Err(e) => {
                        assert!(!expect_ok, "case {id}: unexpected error: {e}");
                    }
                }
            }
            "get" => {
                let doc = &case["doc"];
                let pointer = case["pointer"].as_str().expect("pointer");
                let expect_ok = exp["ok"].as_bool().expect("ok");
                match JsonPointer::get_by_pointer(doc, pointer) {
                    Ok(val) => {
                        assert!(expect_ok, "case {id}: expected error, got {val}");
                        assert_eq!(val, &exp["value"], "case {id}");
                    }
                    Err(e) => {
                        assert!(!expect_ok, "case {id}: unexpected error: {e}");
                    }
                }
            }
            "add" => {
                let mut doc = case["doc"].clone();
                let pointer = case["pointer"].as_str().expect("pointer");
                let value = case["value"].clone();
                let flags = parse_pointer_flags(&case["flags"]);
                let expect_ok = exp["ok"].as_bool().expect("ok");
                let segs = JsonPointer::split_path(pointer)
                    .unwrap_or_else(|e| panic!("case {id}: split_path failed: {e}"));
                match JsonPointer::add(&mut doc, &segs, value, flags) {
                    Ok(()) => {
                        assert!(expect_ok, "case {id}: expected error, got {doc}");
                        assert_eq!(doc, exp["doc"], "case {id}");
                    }
                    Err(e) => {
                        assert!(!expect_ok, "case {id}: unexpected error: {e}");
                    }
                }
            }
            "remove" => {
                let mut doc = case["doc"].clone();
                let pointer = case["pointer"].as_str().expect("pointer");
                let flags = parse_pointer_flags(&case["flags"]);
                let expect_ok = exp["ok"].as_bool().expect("ok");
                let segs = JsonPointer::split_path(pointer)
                    .unwrap_or_else(|e| panic!("case {id}: split_path failed: {e}"));
                match JsonPointer::remove(&mut doc, &segs, flags) {
                    Ok(removed) => {
                        assert!(expect_ok, "case {id}: expected error, got {removed}");
                        assert_eq!(doc, exp["doc"], "case {id}: doc");
                        assert_eq!(removed, exp["removed"], "case {id}: removed");
                    }
                    Err(e) => {
                        assert!(!expect_ok, "case {id}: unexpected error: {e}");
                    }
                }
            }
            other => panic!("case {id}: unknown pointer op {other}"),
        }
    }
}

#[test]
fn patch_builder_op_serialize_and_flags() {
    let mut patch = JsonPatch::new();
    let test_op = PatchOp::test("/a", json!(1));
    assert_eq!(test_op.op_name(), "test");
    assert_eq!(test_op.path(), "/a");
    assert_eq!(test_op.value(), Some(&json!(1)));
    assert_eq!(test_op.from_path(), None);

    let copy_op = PatchOp::copy("/b/0", "/c");
    assert_eq!(copy_op.op_name(), "copy");
    assert_eq!(copy_op.from_path(), Some("/b/0"));
    assert_eq!(copy_op.value(), None);

    patch
        .set_flags(PatchFlags::STRICT_MODE)
        .op(test_op)
        .op(PatchOp::replace("/a", json!(2)))
        .op(PatchOp::add("/b", json!([10, 20])))
        .op(copy_op)
        .op(PatchOp::r#move("/b/1", "/d"))
        .op(PatchOp::remove("/b"));

    assert_eq!(patch.flags(), PatchFlags::STRICT_MODE);
    assert_eq!(patch.len(), 6);

    // Directly test serde::Serialize (not only export()).
    let serialized = serde_json::to_value(&patch).expect("serialize patch via Serialize");
    assert_eq!(serialized, patch.export());

    let json_text = serde_json::to_string(&patch).expect("serialize patch to string");
    let reimported = JsonPatch::from_json_str_with_limits(&json_text, &Limits::default())
        .expect("import patch from json str");
    assert_eq!(reimported.operations(), patch.operations());

    let mut doc = json!({"a": 1});
    reimported.apply(&mut doc).expect("apply built patch");
    assert_eq!(doc, json!({"a": 2, "c": 10, "d": 20}));
}

#[test]
fn error_metadata_accessors_and_pointer_flags_work() {
    // MissingField metadata
    let err = JsonPatch::import(&json!([{"path": "/a"}])).expect_err("missing op");
    assert!(matches!(
        err,
        Error::MissingField {
            field: "op",
            op_index: 0
        }
    ));

    // InvalidFieldType metadata
    let err = JsonPatch::import(&json!([{"op": 123, "path": "/a"}])).expect_err("bad type");
    assert!(matches!(
        err,
        Error::InvalidFieldType {
            field: "op",
            expected_type: "string",
            op_index: 0
        }
    ));

    // Path metadata on `from`
    let mut patch = JsonPatch::new();
    patch.op(PatchOp::copy("/missing", "/dst"));
    let mut doc = json!({});
    let err = patch.apply(&mut doc).expect_err("missing from");
    assert!(matches!(
        err,
        Error::Path {
            op: "copy",
            field: PathField::From,
            op_index: 0,
            ..
        }
    ));

    // PointerFlags STRICT_MODE + SKIP_IF_ISSET + RECURSIVE_KEY_CREATION + TOLERATE_ASSOCIATIVE_ARRAYS
    let mut empty_arr = json!([]);
    assert!(matches!(
        JsonPointer::add(&mut empty_arr, &["key"], json!(1), PointerFlags::STRICT_MODE),
        Err(JsonPointerError::InvalidArrayIndex { .. })
    ));

    let mut target = json!({"k": "keep"});
    JsonPointer::add(
        &mut target,
        &["k"],
        json!("overwrite"),
        PointerFlags::SKIP_IF_ISSET | PointerFlags::TOLERATE_ASSOCIATIVE_ARRAYS,
    )
    .expect("skip_if_isset");
    assert_eq!(target["k"], json!("keep"));

    let mut nested = json!({});
    JsonPointer::add(
        &mut nested,
        &["a", "b"],
        json!(true),
        PointerFlags::RECURSIVE_KEY_CREATION,
    )
    .expect("recursive_key_creation");
    assert_eq!(nested, json!({"a": {"b": true}}));
}

#[test]
fn tolerate_associative_arrays_flags_are_accepted_noops() {
    let a = json!({"x": 1});
    let b = json!({"x": 2});
    let diff = JsonDiff::new(&a, &b, DiffOptions::TOLERATE_ASSOCIATIVE_ARRAYS)
        .expect("diff with tolerate_associative_arrays");
    assert_eq!(diff.diff_cnt(), 1);

    let mut patch = diff.patch().expect("patch present").clone();
    patch.set_flags(PatchFlags::TOLERATE_ASSOCIATIVE_ARRAYS);
    let mut doc = a.clone();
    patch
        .apply(&mut doc)
        .expect("apply with tolerate_associative_arrays");
    assert_eq!(doc, b);
}

#[test]
fn hash_and_value_replace_fixtures_match_php() {
    let suite = load_fixture("hash-and-replace.json");
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let op = case["op"].as_str().expect("op");
        let exp = &case["expected"];

        match op {
            "xor_hash" => {
                let options = parse_diff_options(&case["options"]);
                let path = case["path"].as_str().expect("path");
                let hasher = JsonHash::new(options);
                assert_eq!(hasher.options(), options, "case {id}: hasher options");
                let raw = hasher
                    .xor_hash(&case["data"], path)
                    .unwrap_or_else(|e| panic!("case {id}: xor_hash failed: {e}"));
                assert_eq!(
                    to_hex(&raw),
                    exp["hex"].as_str().expect("hex"),
                    "case {id}: xor_hash hex"
                );
                assert_eq!(
                    raw.len(),
                    exp["len"].as_u64().expect("len") as usize,
                    "case {id}: xor_hash len"
                );
            }
            "value_replace" => {
                let search = case["search"].clone();
                let replace = case["replace"].clone();
                let mut replacer = match case["path_filter"].as_str() {
                    Some(pcre) => {
                        let inner = pcre
                            .strip_prefix('~')
                            .and_then(|s| s.strip_suffix('~'))
                            .unwrap_or(pcre);
                        JsonValueReplace::with_path_filter(search, replace, inner)
                            .unwrap_or_else(|e| panic!("case {id}: regex failed: {e}"))
                    }
                    None => JsonValueReplace::new(search, replace),
                };
                let result = replacer
                    .process(&case["data"])
                    .unwrap_or_else(|e| panic!("case {id}: process failed: {e}"));
                assert_eq!(result, exp["result"], "case {id}: result");
                let exp_paths: Vec<String> = exp["affected_paths"]
                    .as_array()
                    .expect("affected_paths")
                    .iter()
                    .map(|v| v.as_str().expect("path").to_owned())
                    .collect();
                assert_eq!(
                    replacer.affected_paths(),
                    exp_paths.as_slice(),
                    "case {id}: affected_paths"
                );
            }
            other => panic!("case {id}: unknown op {other}"),
        }
    }
}
