use super::*;
use serde_json::json;

#[test]
fn validates_ids_and_merges_state() {
    assert!(validate_id("glyph").is_ok());
    assert!(validate_id("my_app-2").is_ok());
    assert!(validate_id("../bad").is_err());
    assert!(validate_id("").is_err());

    let mut base = json!({"a": 1, "nested": {"x": 10, "y": 20}});
    merge_json(&mut base, json!({"nested": {"y": 99, "z": 30}, "b": 2}));
    assert_eq!(base, json!({"a": 1, "b": 2, "nested": {"x": 10, "y": 99, "z": 30}}));
    merge_json(&mut base, json!({"a": null}));
    assert!(base.get("a").is_none());
}

#[test]
fn injects_sdk_before_closing_head() {
    let html = "<!doctype html><html><head><title>Test</title></head><body>Hi</body></html>";
    let out = inject_sdk_into_html("glyph", html);
    assert!(out.contains("/sdk/world.css"));
    assert!(out.contains("/sdk/world.js"));
    assert!(out.contains(r#"window.__WORLD_APP_ID__ = "glyph""#));
    assert!(out.find("/sdk/world.js").unwrap() < out.find("</head>").unwrap());
}

#[test]
fn webhook_ssrf_guard_blocks_metadata_and_non_http() {
    assert!(validate_webhook_url("https://hooks.example.com/world").is_ok());
    assert!(validate_webhook_url("http://127.0.0.1:9000/hook").is_ok());
    assert!(validate_webhook_url("file:///etc/passwd").is_err());
    assert!(validate_webhook_url("gopher://127.0.0.1:6379/_INFO").is_err());
    assert!(validate_webhook_url("http://169.254.169.254/latest/meta-data/").is_err());
    assert!(validate_webhook_url("http://169.254.170.2/v2/credentials").is_err());
    assert!(validate_webhook_url("http://[fd00:ec2::254]/latest/meta-data/").is_err());
    assert!(validate_webhook_url("http://[fe80::1]/").is_err());
    assert!(validate_webhook_url("http://metadata.google.internal/computeMetadata/v1/").is_err());
    assert!(validate_webhook_url("http://0.0.0.0/").is_err());
}
