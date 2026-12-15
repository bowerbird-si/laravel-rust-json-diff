//! Integration tests for the Laravel for Rust adapter (`JsonDiffServiceProvider`, `JsonDiffConfig`,
//! and `JsonDiffService`).

use laravel::Application;
use laravel_rust_json_diff::{
    ConfigError, DiffOptions, Error, HARD_MAX_DEPTH, JsonDiffConfig, JsonDiffService,
    JsonDiffServiceProvider, LimitError,
};
use serde_json::json;

fn app_builder() -> laravel::foundation::ApplicationBuilder {
    Application::configure()
        .with_env("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
        .with_env("APP_ENV", "testing")
}

#[tokio::test]
async fn provider_registers_and_resolves_service() {
    let app = app_builder()
        .with_envs([
            ("JSON_DIFF_REARRANGE_ARRAYS", "true"),
            ("JSON_DIFF_MAX_DEPTH", "16"),
        ])
        .with_providers(|providers| {
            providers.add(JsonDiffServiceProvider::new());
        })
        .create();

    app.boot()
        .await
        .expect("application should boot with valid config");

    let service = app.resolve::<JsonDiffService>().await;
    assert!(std::ptr::eq(&*service, &*app.resolve::<JsonDiffService>().await));

    assert!(service.config().rearrange_arrays);
    assert_eq!(service.limits().max_depth(), 16);

    let orig = json!([{"id": 1, "v": "a"}, {"id": 2, "v": "b"}]);
    let next = json!([{"id": 2, "v": "b2"}, {"id": 1, "v": "a"}]);
    let diff = service.diff(&orig, &next).expect("diff should succeed");
    assert_eq!(diff.diff_cnt(), 1);
    assert_eq!(diff.modified_paths(), ["/1/v"]);

    let mut target = orig.clone();
    let patch = diff.patch().expect("patch should be generated");
    service
        .apply_patch(&mut target, patch)
        .expect("patch should apply");
    assert_eq!(&target, diff.rearranged());

    let merge = service.merge_patch_diff(&orig, &next).expect("merge patch diff");
    let mut merged = orig.clone();
    service
        .apply_merge_patch(&mut merged, &merge)
        .expect("merge patch apply");
    assert_eq!(merged, next);
}

#[tokio::test]
async fn provider_boot_rejects_zero_limits() {
    let app = app_builder()
        .with_env("JSON_DIFF_MAX_PATCH_OPS", "0")
        .with_providers(|providers| {
            providers.add(JsonDiffServiceProvider::new());
        })
        .create();

    let result = app.boot().await;
    assert!(result.is_err(), "zero limit must fail application boot");
}

#[test]
fn config_validate_reports_zero_limits() {
    let mut cfg = JsonDiffConfig::default();
    cfg.max_nodes = 0;
    assert_eq!(cfg.validate(), Err(ConfigError::ZeroLimit("JSON_DIFF_MAX_NODES")));

    let mut work_cfg = JsonDiffConfig::default();
    work_cfg.max_work_steps = 0;
    assert_eq!(
        work_cfg.validate(),
        Err(ConfigError::ZeroLimit("JSON_DIFF_MAX_WORK_STEPS"))
    );
    assert_eq!(
        JsonDiffService::try_new(work_cfg).unwrap_err(),
        ConfigError::ZeroLimit("JSON_DIFF_MAX_WORK_STEPS")
    );

    let mut huge_depth = JsonDiffConfig::default();
    huge_depth.max_depth = HARD_MAX_DEPTH * 10;
    let service = JsonDiffService::try_new(huge_depth).expect("valid config");
    assert_eq!(service.limits().effective_max_depth(), HARD_MAX_DEPTH);
}

#[test]
fn service_enforces_configured_limits_on_untrusted_inputs() {
    let mut cfg = JsonDiffConfig::default();
    cfg.max_document_bytes = 32;
    cfg.max_patch_ops = 1;
    let service = JsonDiffService::new(cfg);

    let big = format!("{{\"k\":\"{}\"}}", "x".repeat(64));
    assert!(matches!(
        service.parse_json_str(&big),
        Err(Error::LimitExceeded(LimitError::DocumentBytesExceeded {
            limit: 32,
            ..
        }))
    ));

    let mut ops_cfg = JsonDiffConfig::default();
    ops_cfg.max_patch_ops = 1;
    let ops_service = JsonDiffService::new(ops_cfg);
    let too_many_ops = r#"[{"op":"add","path":"/a","value":1},{"op":"add","path":"/b","value":2}]"#;
    assert!(matches!(
        ops_service.parse_patch_str(too_many_ops),
        Err(Error::LimitExceeded(LimitError::PatchOpsExceeded {
            count: 2,
            limit: 1
        }))
    ));
}

#[test]
fn service_pointer_hash_and_value_replace_work() {
    let service = JsonDiffService::new(JsonDiffConfig::default());
    let doc = json!({"data": [{"a": "b"}, {"a": "b"}], "other": {"a": "b"}});

    assert_eq!(
        service.get_pointer(&doc, "/data/0/a").expect("pointer get"),
        &json!("b")
    );
    assert!(!service.hash(&doc).expect("hash").is_empty());

    let mut replacer = service
        .value_replace(json!({"a": "b"}), json!({"a": "c"}), Some(".*/data/.*"))
        .expect("value_replace");
    let updated = replacer.process(&doc).expect("process");
    assert_eq!(
        updated,
        json!({"data": [{"a": "c"}, {"a": "c"}], "other": {"a": "b"}})
    );
    assert_eq!(replacer.affected_paths(), ["/data/0", "/data/1"]);

    let diff = service
        .diff_with_options(&doc, &updated, DiffOptions::SKIP_TEST_OPS, &["/data/1/a"])
        .expect("diff_with_options");
    assert_eq!(diff.diff_cnt(), 1);
}
