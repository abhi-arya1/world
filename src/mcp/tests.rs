use super::*;
use super::compact::compact_control;
use super::helpers::{event_matches_where, parse_do_steps, parse_where_filters, run_resp_to_mcp};
use crate::types::*;

#[test]
fn mcp_default_surface_exposes_core_primitives_and_with_fs_adds_three() {
    let base = tool_definitions(false);
    let base_names: Vec<&str> = base
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        base_names,
        vec![
            "world_see",
            "world_run",
            "world_ax",
            "world_windows",
            "world_do",
            "world_open",
            "world_clipboard",
            "world_display",
            "world_widget",
            "world_notify",
            "world_event",
            "world_web",
        ]
    );

    let full = tool_definitions(true);
    let full_names: Vec<&str> = full
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(full_names.len(), base_names.len() + 3);
    assert!(full_names.contains(&"world_sh"));
    assert!(full_names.contains(&"world_write"));
    assert!(full_names.contains(&"world_read"));
}

#[test]
fn unix_socket_world_server_is_local_not_remote() {
    assert!(!is_remote_server_spec("/tmp/world.sock"));
    assert!(!is_remote_server_spec("unix:///run/user/1000/world.sock"));
    assert!(!is_remote_server_spec("local"));
    assert!(!is_remote_server_spec("localhost"));
    assert!(is_remote_server_spec("100.98.1.42:47831"));
    assert!(is_remote_server_spec("macbook"));
}

#[test]
fn compact_control_flattens_bounds_and_drops_defaults() {
    let c = ControlInfo {
        id: "ax-1234abcd".into(),
        role: "button".into(),
        name: "Submit".into(),
        enabled: true,
        focused: false,
        bounds: Some(Rect { x: 10, y: 20, w: 80, h: 30 }),
        selector: Some("#submit".into()),
    };
    let full = serde_json::to_string(&c).unwrap();
    let compact = serde_json::to_string(&compact_control(&c)).unwrap();
    assert!(compact.len() < full.len(), "compact={compact} full={full}");
    let v: Value = serde_json::from_str(&compact).unwrap();
    assert_eq!(v["b"], json!([10, 20, 80, 30]));
    assert_eq!(v["sel"], json!("#submit"));
    assert!(v.get("enabled").is_none());
    assert!(v.get("focused").is_none());

    let disabled = ControlInfo { enabled: false, focused: true, selector: None, ..c };
    let dv = compact_control(&disabled);
    assert_eq!(dv["enabled"], json!(false));
    assert_eq!(dv["focused"], json!(true));
}

#[test]
fn run_resp_to_mcp_sets_is_error_consistently() {
    let failed = RunResponse {
        ok: false,
        error: Some("step 0 [web_fill]: selector #nope not found".into()),
        failed_step: Some(0),
        steps_done: 0,
        results: vec![StepResult {
            index: 0,
            op: "web_fill".into(),
            ok: false,
            note: None,
            error: Some("selector #nope not found".into()),
        }],
        elapsed_ms: 12,
        settled_ms: 0,
        screen: (1280, 720),
        active: None,
        pointer: None,
        jpeg_b64: None,
        format: None,
        image_size: None,
        scale_x: None,
        scale_y: None,
        ax: None,
        ax_unchanged: None,
        ax_note: None,
    };
    let out = run_resp_to_mcp(failed).unwrap();
    assert!(out.is_error);
    let meta: Value = serde_json::from_str(out.content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(meta["ok"], json!(false));
    assert_eq!(meta["failed_step"], json!(0));
}

#[tokio::test]
async fn handle_jsonrpc_initialize_and_tools_list() {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}});
    let resp = handle_jsonrpc_request(&init, None, Duration::from_secs(5), false, false).await.unwrap();
    assert_eq!(resp["result"]["serverInfo"]["name"], json!("world"));

    let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    assert!(handle_jsonrpc_request(&notif, None, Duration::from_secs(5), false, false).await.is_none());

    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let lresp = handle_jsonrpc_request(&list, None, Duration::from_secs(5), false, false).await.unwrap();
    let tools = lresp["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 12);
    // Verify display parameter is exposed on all display-scoped tools
    for name in ["world_see", "world_do", "world_open", "world_ax", "world_windows", "world_web", "world_run"] {
        let t = tools.iter().find(|x| x["name"] == name).unwrap_or_else(|| panic!("missing {name}"));
        assert!(
            t["inputSchema"]["properties"].get("display").is_some(),
            "{name} must accept optional 'display'"
        );
    }
}

#[tokio::test]
async fn mcp_schema_and_event_kinds_work_offline() {
    let req = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"world_widget","arguments":{"action":"schema"}}});
    let resp = handle_jsonrpc_request(&req, None, Duration::from_secs(5), false, false).await.unwrap();
    assert_eq!(resp["result"]["isError"], json!(false));
    let txt = resp["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(txt).unwrap();
    assert_eq!(parsed["title"], json!("World WidgetSpec"));
    assert!(parsed["size_budgets"]["small"].is_object());
    assert!(parsed["size_budgets"]["medium"].is_object());
    assert!(parsed["size_budgets"]["large"].is_object());

    let ev_req = json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"world_event","arguments":{"action":"kinds"}}});
    let ev_resp = handle_jsonrpc_request(&ev_req, None, Duration::from_secs(5), false, false).await.unwrap();
    assert_eq!(ev_resp["result"]["isError"], json!(false));
    let ev_txt = ev_resp["result"]["content"][0]["text"].as_str().unwrap();
    let ev_parsed: Value = serde_json::from_str(ev_txt).unwrap();
    assert!(ev_parsed["kinds"].as_array().unwrap().len() >= 10);
}

#[test]
fn mcp_parse_do_steps_and_where_filters() {
    let single = parse_do_steps(&json!({"step": "click 100 200"})).unwrap();
    assert_eq!(single.len(), 1);
    let mixed = parse_do_steps(&json!({
        "steps": ["key cmd+l", {"op": "paste", "text": "hello", "enter": true}]
    })).unwrap();
    assert_eq!(mixed.len(), 2);

    let ev = WorldEvent {
        seq: 7,
        ts_ms: 1234,
        kind: "window_focused".into(),
        source: "watcher".into(),
        data: json!({"app": "Google Chrome", "title": "GitHub — World"}),
    };
    let f1 = parse_where_filters(&json!({"where_filters": ["app~chrome", "title~github"]}));
    assert!(event_matches_where(&ev, &f1));
    let f2 = parse_where_filters(&json!({"where_filters": ["app=Safari"]}));
    assert!(!event_matches_where(&ev, &f2));
}

#[tokio::test]
async fn mcp_resources_list_and_read_skills() {
    let init = json!({"jsonrpc":"2.0","id":10,"method":"initialize","params":{"protocolVersion":"2024-11-05"}});
    let ir = handle_jsonrpc_request(&init, None, Duration::from_secs(5), false, false).await.unwrap();
    assert_eq!(ir["result"]["capabilities"]["resources"]["listChanged"], json!(false));

    let lr = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":11,"method":"resources/list"}), None, Duration::from_secs(5), false, false).await.unwrap();
    let uris: Vec<&str> = lr["result"]["resources"].as_array().unwrap().iter().filter_map(|r| r["uri"].as_str()).collect();
    assert_eq!(uris, vec!["world://skill", "world://skill/verify"]);

    for uri in ["world://skill", "world://skill/verify"] {
        let rr = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":12,"method":"resources/read","params":{"uri":uri}}), None, Duration::from_secs(5), false, false).await.unwrap();
        let c = &rr["result"]["contents"][0];
        assert_eq!(c["mimeType"], json!("text/markdown"));
        assert!(!c["text"].as_str().unwrap().trim().is_empty());
    }
    let err = handle_jsonrpc_request(&json!({"jsonrpc":"2.0","id":13,"method":"resources/read","params":{"uri":"world://missing"}}), None, Duration::from_secs(5), false, false).await.unwrap();
    assert_eq!(err["error"]["code"], json!(-32602));
}
