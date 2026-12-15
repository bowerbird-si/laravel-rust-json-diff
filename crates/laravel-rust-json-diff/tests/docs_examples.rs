//! Compiles and executes the code examples shown in `docs/` and `docs/home.toml`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use laravel::Application;
use laravel_rust_json_diff::{
    DiffOptions, Error, JsonDiff, JsonDiffConfig, JsonDiffService, JsonDiffServiceProvider, JsonMergePatch,
    JsonPatch, JsonPointer, JsonPointerError, JsonValueReplace, Limits, PointerFlags,
};
use serde_json::{Value, json};

#[test]
fn home_diff_and_patch_example() -> Result<(), Error> {
    let original = json!([
        {"sku": "A1", "qty": 2},
        {"sku": "B2", "qty": 1}
    ]);
    let updated = json!([
        {"sku": "B2", "qty": 3},
        {"sku": "A1", "qty": 2}
    ]);

    let diff = JsonDiff::new(&original, &updated, DiffOptions::REARRANGE_ARRAYS)?;
    assert_eq!(diff.modified_paths(), ["/1/qty"]);

    let mut target = original.clone();
    if let Some(patch) = diff.patch() {
        patch.apply(&mut target)?;
    }
    assert_eq!(&target, diff.rearranged());
    Ok(())
}

#[test]
fn home_merge_patch_example() -> Result<(), Error> {
    let mut doc = json!({
        "title": "Goodbye!",
        "author": {"givenName": "Jane", "familyName": "Placeholder"},
        "tags": ["example", "sample"]
    });
    let patch = json!({
        "title": "Hello!",
        "author": {"familyName": null},
        "tags": ["example"]
    });

    JsonMergePatch::apply(&mut doc, &patch)?;
    assert_eq!(doc["title"], json!("Hello!"));
    assert!(doc["author"].get("familyName").is_none());
    Ok(())
}

#[tokio::test]
async fn home_and_getting_started_laravel_example() -> laravel::Result<()> {
    let app = Application::configure()
        .with_env("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
        .with_env("APP_ENV", "testing")
        .with_env("JSON_DIFF_REARRANGE_ARRAYS", "true")
        .with_providers(|providers| {
            providers.add(JsonDiffServiceProvider::new());
        })
        .create();
    app.boot().await?;

    let service = app.resolve::<JsonDiffService>().await;
    let diff = service
        .diff(&json!({"a": 1}), &json!({"a": 2}))
        .map_err(|err| laravel::abort_with(422, err.to_string()))?;
    assert_eq!(diff.diff_cnt(), 1);
    Ok(())
}

#[test]
fn configuration_bounded_patch_example() -> Result<(), Error> {
    let limits = Limits::default()
        .with_max_depth(32)
        .with_max_document_bytes(256 * 1024)
        .with_max_nodes(5_000)
        .with_max_patch_ops(100)
        .with_max_pointer_segments(32)
        .with_max_work_steps(200_000);

    let raw_patch = r#"[{"op":"replace","path":"/status","value":"published"},{"op":"add","path":"/tags/-","value":"v2"}]"#;
    let patch = JsonPatch::from_json_str_with_limits(raw_patch, &limits)?;
    let mut doc = json!({"status": "draft", "tags": ["v1"]});
    patch.apply_with_limits(&mut doc, &limits)?;
    assert_eq!(doc, json!({"status": "published", "tags": ["v1", "v2"]}));
    Ok(())
}

#[test]
fn cookbook_review_spec_changes_example() -> Result<(), Error> {
    let v1 = json!({
        "generated_at": "2026-12-01T00:00:00Z",
        "parameters": [
            {"name": "limit", "in": "query", "required": false},
            {"name": "cursor", "in": "query", "required": false}
        ],
        "deprecated_flag": true
    });

    let v2 = json!({
        "generated_at": "2026-12-15T00:00:00Z",
        "parameters": [
            {"name": "cursor", "in": "query", "required": true},
            {"name": "limit", "in": "query", "required": false}
        ]
    });

    let diff = JsonDiff::with_skip_paths(
        &v1,
        &v2,
        DiffOptions::REARRANGE_ARRAYS | DiffOptions::COLLECT_MODIFIED_DIFF,
        &["/generated_at"],
    )?;

    assert_eq!(diff.removed_paths(), ["/deprecated_flag"]);
    assert_eq!(diff.modified_paths(), ["/parameters/1/required"]);
    assert_eq!(diff.modified_diff().len(), 1);
    assert_eq!(diff.modified_diff()[0].original, json!(false));
    assert_eq!(diff.modified_diff()[0].new, json!(true));
    Ok(())
}

#[test]
fn cookbook_atomic_patch_example() {
    fn handle_patch_request(current: &mut Value, raw_patch: &str) -> Result<(), Error> {
        let mut config = JsonDiffConfig::default();
        config.strict_patch_mode = true;
        config.max_patch_ops = 50;
        config.max_nodes = 2_000;
        let service = JsonDiffService::new(config);

        let patch = service.parse_patch_str(raw_patch)?;
        service.apply_patch(current, &patch)
    }

    let mut doc = json!({"version": 1, "title": "Draft"});
    let failing_patch = r#"[
        {"op": "replace", "path": "/title", "value": "Published"},
        {"op": "test", "path": "/version", "value": 2}
    ]"#;

    let err = handle_patch_request(&mut doc, failing_patch).unwrap_err();
    assert!(matches!(err, Error::TestFailed { .. }));
    assert_eq!(doc["title"], json!("Draft"));
}

#[test]
fn cookbook_merge_patch_workflow_example() -> Result<(), Error> {
    let original = json!({
        "title": "Goodbye!",
        "author": {"givenName": "Jane", "familyName": "Placeholder"},
        "tags": ["example", "sample"]
    });
    let desired = json!({
        "title": "Hello!",
        "author": {"givenName": "Jane"},
        "tags": ["example"]
    });

    let merge_patch = JsonMergePatch::diff(&original, &desired)?;
    assert_eq!(merge_patch["author"]["familyName"], json!(null));

    let mut target = original.clone();
    JsonMergePatch::apply(&mut target, &merge_patch)?;
    assert_eq!(target, desired);
    Ok(())
}

#[test]
fn cookbook_pointer_workflow_example() -> Result<(), JsonPointerError> {
    let mut doc = json!({"a/b": 1, "c%d": ["first", "second"]});

    let escaped = JsonPointer::build_path(&["a/b"], false);
    assert_eq!(escaped, "/a~1b");
    assert_eq!(JsonPointer::get_by_pointer(&doc, &escaped)?, &json!(1));
    assert_eq!(JsonPointer::get_by_pointer(&doc, "#/c%25d/1")?, &json!("second"));

    let segs = JsonPointer::split_path("/nested/deep/value")?;
    JsonPointer::add(&mut doc, &segs, json!(42), PointerFlags::RECURSIVE_KEY_CREATION)?;
    assert_eq!(JsonPointer::get(&doc, &segs)?, &json!(42));

    let removed = JsonPointer::remove(&mut doc, &JsonPointer::split_path("/c%d/0")?, PointerFlags::NONE)?;
    assert_eq!(removed, json!("first"));
    assert_eq!(doc["c%d"], json!(["second"]));
    Ok(())
}

#[test]
fn cookbook_replace_matching_nodes_example() -> Result<(), Error> {
    let data = json!({
        "data": [
            {"a": "b", "c": "d"},
            {"c": "d", "a": "b"},
            {"c": "d"}
        ],
        "o": {"a": "b", "c": "d"}
    });

    let mut replacer = JsonValueReplace::with_path_filter(
        json!({"a": "b", "c": "d"}),
        json!({"a": "b", "c": "d", "e": "f"}),
        ".*/data/.*",
    )?;

    let updated = replacer.process(&data)?;
    assert_eq!(replacer.affected_paths(), ["/data/0", "/data/1"]);
    assert_eq!(updated["o"], json!({"a": "b", "c": "d"}));
    assert_eq!(updated["data"][0]["e"], json!("f"));
    Ok(())
}
