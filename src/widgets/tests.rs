use super::spec::default_sizes;
use super::validate::{MAX_WIDGET_NESTING_DEPTH, MAX_WIDGET_PAYLOAD_BYTES, max_item_depth};
use super::*;
use crate::config::TEST_ENV_LOCK as ENV_LOCK;

fn make_stat(label: &str, value: &str, delta: Option<&str>, tone: Option<&str>) -> WidgetItem {
    WidgetItem::Stat {
        label: label.into(),
        value: value.into(),
        delta: delta.map(Into::into),
        tone: tone.map(Into::into),
        color: None,
        size: None,
        mono: None,
        bold: None,
        align: None,
    }
}

fn make_text(text: &str) -> WidgetItem {
    WidgetItem::Text {
        text: text.into(),
        muted: None,
        size: None,
        mono: None,
        bold: None,
        align: None,
        color: None,
    }
}

#[test]
fn widget_id_validation() {
    assert!(validate_widget_id("inbox-count").is_ok());
    assert!(validate_widget_id("ci_status_1").is_ok());
    assert!(validate_widget_id("").is_err());
    assert!(validate_widget_id("../etc").is_err());
    assert!(validate_widget_id("has space").is_err());
}

#[test]
fn widget_crud_roundtrip() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = std::env::temp_dir().join(format!("world-widgets-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    unsafe { std::env::set_var("WORLD_HOME", &tmp); }

    let spec = upsert_widget(
        "deploy-status",
        UpsertWidgetRequest {
            title: "Deploys".into(),
            subtitle: Some("prod".into()),
            icon: Some("bolt.fill".into()),
            hide_header: None,
            surface: Some("tinted".into()),
            accent: Some("green".into()),
            bg: None,
            bg_end: None,
            sizes: None,
            items: vec![
                make_stat("Healthy", "4/4", Some("100%"), Some("ok")),
                WidgetItem::Row {
                    label: "world.abhia.dev".into(),
                    value: Some("200".into()),
                    badge: Some("live".into()),
                    tone: Some("ok".into()),
                },
                WidgetItem::Status {
                    label: "Worker".into(),
                    state: "Healthy".into(),
                    detail: Some("us-west".into()),
                    tone: Some("ok".into()),
                },
                WidgetItem::List {
                    heading: Some("Recent".into()),
                    items: vec!["v0.3.1 live".into(), "iOS pairing ready".into()],
                },
            ],
            actions: vec![WidgetAction {
                id: "redeploy".into(),
                label: "Redeploy".into(),
                icon: Some("arrow.clockwise".into()),
                style: Some("primary".into()),
                ask: Some("Redeploy prod worker".into()),
                open: None,
                run: None,
                payload: Some(serde_json::json!({ "env": "prod" })),
            }],
            open_target: Some("app:triage-deck".into()),
            refresh_secs: Some(60),
            notify: Some("Deploy healthy: 4/4 live".into()),
            webhook_url: None,
        },
    )
    .unwrap();

    assert_eq!(spec.id, "deploy-status");
    assert_eq!(spec.surface.as_deref(), Some("tinted"));
    assert_eq!(spec.sizes, vec![WidgetSize::Small, WidgetSize::Medium]);

    let fetched = get_widget("deploy-status").unwrap().unwrap();
    assert_eq!(fetched.title, "Deploys");
    assert_eq!(fetched.items.len(), 4);
    assert_eq!(fetched.actions.len(), 1);
    assert_eq!(fetched.actions[0].ask.as_deref(), Some("Redeploy prod worker"));

    let all = list_widgets().unwrap();
    assert_eq!(all.len(), 1);

    let (_, act) = resolve_widget_action(
        "deploy-status",
        &TriggerWidgetActionRequest {
            action_id: "redeploy".into(),
            payload: None,
            device: Some("iphone".into()),
        },
    )
    .unwrap();
    assert!(act.is_some());

    assert!(delete_widget("deploy-status").unwrap());
    assert!(!delete_widget("deploy-status").unwrap());
    assert!(get_widget("deploy-status").unwrap().is_none());

    let _ = std::fs::remove_dir_all(&tmp);
    unsafe { std::env::remove_var("WORLD_HOME"); }
}

#[test]
fn v1_widget_json_deserializes_identically() {
    let v1_json = serde_json::json!({
        "id": "legacy-v1",
        "title": "Legacy",
        "accent": "blue",
        "sizes": ["small", "medium"],
        "items": [
            { "kind": "metric", "label": "PRs", "value": "12", "delta": "+2", "tone": "ok" },
            { "kind": "kv", "label": "Build", "value": "green" },
            { "kind": "progress", "label": "Tests", "value": 0.9 },
            { "kind": "text", "text": "All clear", "muted": true }
        ],
        "actions": []
    });
    let spec: WidgetSpec = serde_json::from_value(v1_json).expect("v1 JSON must deserialize");
    assert_eq!(spec.id, "legacy-v1");
    assert!(spec.surface.is_none());
    assert!(spec.hide_header.is_none());
    assert!(spec.bg.is_none());
    assert_eq!(spec.items.len(), 4);
    assert!(validate_widget_spec(&spec).iter().all(|w| !w.contains("surface")));
}

#[test]
fn pair_url_and_qr_generation() {
    let pair = build_pair_url("https://world-mbp.tail1234.ts.net/", "Abhi's MacBook Pro");
    assert_eq!(
        pair,
        "world://pair?url=https%3A%2F%2Fworld-mbp.tail1234.ts.net&name=Abhi%27s%20MacBook%20Pro"
    );
    let qr = render_terminal_qr(&pair).unwrap();
    assert!(qr.lines().count() >= 10);
    assert!(qr.contains('█') || qr.contains('▀') || qr.contains('▄'));
}

#[test]
fn widget_schema_is_complete_and_examples_validate() {
    let schema = widget_schema_json();
    assert_eq!(schema["title"], "World WidgetSpec");
    assert!(schema["description"].as_str().unwrap().contains("Actions are optional"));

    for size in ["small", "medium", "large"] {
        assert!(schema["size_budgets"][size].is_object(), "missing size budget for {size}");
        let ex = &schema["examples"][size];
        assert!(ex.is_object(), "missing example for {size}");

        let req: UpsertWidgetRequest =
            serde_json::from_value(ex.clone()).expect("example should deserialize");
        let spec = WidgetSpec {
            id: format!("example-{size}"),
            title: req.title,
            subtitle: req.subtitle,
            icon: req.icon,
            hide_header: req.hide_header,
            surface: req.surface,
            accent: req.accent,
            bg: req.bg,
            bg_end: req.bg_end,
            sizes: req.sizes.unwrap_or_else(default_sizes),
            items: req.items,
            actions: req.actions,
            open_target: req.open_target,
            refresh_secs: req.refresh_secs,
            notify: req.notify,
            webhook_url: None,
            updated_at_ms: 0,
        };
        let warnings = validate_widget_spec(&spec);
        assert!(
            warnings.is_empty(),
            "example '{size}' should have 0 warnings, got: {warnings:?}"
        );
    }

    let kinds: Vec<&str> = schema["$defs"]["WidgetItem"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["title"].as_str())
        .collect();
    for expected in [
        "stat", "row", "list", "status", "progress", "text",
        "columns", "vstack", "card", "divider", "spacer", "pills",
        "sparkline", "gauge", "image",
    ] {
        assert!(kinds.contains(&expected), "missing schema item kind '{expected}'");
    }
}

#[test]
fn validate_widget_spec_gives_soft_hints_and_allows_creative_layouts() {
    let bad = WidgetSpec {
        id: "bad-widget".into(),
        title: "This title is way too long for a small iOS widget card".into(),
        subtitle: None,
        icon: None,
        hide_header: None,
        surface: Some("neon-glass".into()),
        accent: Some("neon-pink".into()),
        bg: Some("not-a-color".into()),
        bg_end: None,
        sizes: vec![WidgetSize::Small],
        items: vec![
            make_stat("A", "1", None, None),
            WidgetItem::Progress {
                label: "Build".into(),
                value: 1.5,
                detail: None,
                tone: None,
                color: None,
            },
            WidgetItem::List {
                heading: None,
                items: vec!["1".into(), "2".into(), "3".into(), "4".into()],
            },
            make_text("overflow fourth item"),
        ],
        actions: vec![
            WidgetAction {
                id: "".into(),
                label: "Empty ID".into(),
                icon: None,
                style: Some("weird".into()),
                ask: None,
                open: None,
                run: None,
                payload: None,
            },
            WidgetAction {
                id: "dup".into(),
                label: "One".into(),
                icon: None,
                style: None,
                ask: Some("hi".into()),
                open: None,
                run: None,
                payload: None,
            },
            WidgetAction {
                id: "dup".into(),
                label: "Two".into(),
                icon: None,
                style: None,
                ask: Some("hi".into()),
                open: None,
                run: None,
                payload: None,
            },
        ],
        open_target: None,
        refresh_secs: Some(5),
        notify: None,
        webhook_url: None,
        updated_at_ms: 0,
    };

    let warnings = validate_widget_spec(&bad);
    assert!(warnings.iter().any(|w| w.contains("surface")));
    assert!(warnings.iter().any(|w| w.contains("accent")));
    assert!(warnings.iter().any(|w| w.contains("bg")));
    assert!(warnings.iter().any(|w| w.contains("refresh_secs")));
    assert!(warnings.iter().any(|w| w.contains("title is")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small density hint of 3")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small density hint of 2")));
    assert!(warnings.iter().any(|w| w.contains("outside 0.0..=1.0")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small density hint of 3")));
    assert!(warnings.iter().any(|w| w.contains("id must not be empty")));
    assert!(warnings.iter().any(|w| w.contains("duplicate action id 'dup'")));
    assert!(warnings.iter().any(|w| w.contains("unknown style")));
    assert!(warnings.iter().any(|w| w.contains("no ask/open/run/payload")));
}

#[test]
fn v2_composable_primitives_preview_and_sanity_bounds() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = std::env::temp_dir().join(format!("world-widgets-v2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    unsafe { std::env::set_var("WORLD_HOME", &tmp); }

    // Full-bleed (hide_header: true) composable widget with hex colors, nested card, sparkline, gauge, pills, image
    let saved = upsert_widget(
        "cockpit-v2",
        UpsertWidgetRequest {
            title: String::new(),
            subtitle: None,
            icon: None,
            hide_header: Some(true),
            surface: Some("gradient".into()),
            accent: Some("#4BC188FF".into()),
            bg: Some("#101722".into()),
            bg_end: Some("#18231D".into()),
            sizes: Some(vec![WidgetSize::Large]),
            items: vec![
                WidgetItem::Columns {
                    columns: vec![
                        WidgetColumn {
                            label: "CPU".into(),
                            value: "38%".into(),
                            delta: Some("-4%".into()),
                            tone: Some("ok".into()),
                            color: None,
                            progress: Some(0.38),
                        },
                        WidgetColumn {
                            label: "RAM".into(),
                            value: "11.2G".into(),
                            delta: None,
                            tone: None,
                            color: Some("#5B9BF8".into()),
                            progress: Some(0.62),
                        },
                    ],
                    children: vec![],
                    spacing: Some(8),
                },
                WidgetItem::Columns {
                    columns: vec![],
                    children: vec![
                        WidgetItem::Card {
                            title: Some("Ring".into()),
                            children: vec![WidgetItem::Gauge {
                                label: "SLA".into(),
                                value: 0.92,
                                display: Some("92%".into()),
                                subtitle: Some("p95".into()),
                                tone: Some("ok".into()),
                                color: None,
                            }],
                            bg: Some("#16202F".into()),
                            border: Some("#4FB4E644".into()),
                            padding: Some(8),
                        },
                        WidgetItem::VStack {
                            children: vec![
                                WidgetItem::Sparkline {
                                    label: Some("Req/s".into()),
                                    values: vec![10.0, 20.0, 15.0, 32.0, 28.0, 44.0],
                                    value: Some("44".into()),
                                    delta: Some("+18%".into()),
                                    tone: Some("ok".into()),
                                    color: None,
                                    style: Some("bars".into()),
                                },
                                WidgetItem::Pills {
                                    items: vec![WidgetPill {
                                        label: "live".into(),
                                        icon: Some("bolt.fill".into()),
                                        tone: Some("ok".into()),
                                        color: None,
                                    }],
                                },
                            ],
                            spacing: Some(6),
                            align: Some("leading".into()),
                        },
                    ],
                    spacing: Some(8),
                },
                WidgetItem::Divider {},
                WidgetItem::Image {
                    display_id: Some("disp-1".into()),
                    data_url: None,
                    url: None,
                    caption: Some("Browser".into()),
                    height: Some(80),
                },
            ],
            actions: vec![],
            open_target: None,
            refresh_secs: Some(300),
            notify: None,
            webhook_url: None,
        },
    )
    .expect("v2 hide_header composable widget should save cleanly");

    assert_eq!(max_item_depth(&saved.items), 3);
    assert!(validate_widget_spec(&saved).is_empty());

    let preview = render_widget_ascii_preview(&saved);
    assert!(preview.contains("cockpit-v2 (LARGE 4×4 · gradient)"));
    assert!(preview.contains("CPU"));
    assert!(preview.contains("RAM"));
    assert!(preview.contains("92%"));
    assert!(preview.contains("live:disp-1"));
    assert!(preview.chars().any(|c| "▁▂▃▄▅▆▇█".contains(c)));

    // Hard sanity guard: nesting depth > MAX_WIDGET_NESTING_DEPTH is rejected
    let too_deep = WidgetItem::VStack {
        children: vec![WidgetItem::VStack {
            children: vec![WidgetItem::VStack {
                children: vec![WidgetItem::VStack {
                    children: vec![make_text("depth 5")],
                    spacing: None,
                    align: None,
                }],
                spacing: None,
                align: None,
            }],
            spacing: None,
            align: None,
        }],
        spacing: None,
        align: None,
    };
    assert_eq!(max_item_depth(&[too_deep.clone()]), MAX_WIDGET_NESTING_DEPTH + 1);
    let deep_res = upsert_widget(
        "too-deep",
        UpsertWidgetRequest {
            title: "Deep".into(),
            subtitle: None,
            icon: None,
            hide_header: None,
            surface: None,
            accent: None,
            bg: None,
            bg_end: None,
            sizes: None,
            items: vec![too_deep],
            actions: vec![],
            open_target: None,
            refresh_secs: None,
            notify: None,
            webhook_url: None,
        },
    );
    assert!(deep_res.is_err());

    // Hard sanity guard: invalid image scheme rejected
    let bad_img = upsert_widget(
        "bad-img",
        UpsertWidgetRequest {
            title: "Img".into(),
            subtitle: None,
            icon: None,
            hide_header: None,
            surface: None,
            accent: None,
            bg: None,
            bg_end: None,
            sizes: None,
            items: vec![WidgetItem::Image {
                display_id: None,
                data_url: None,
                url: Some("file:///etc/passwd".into()),
                caption: None,
                height: None,
            }],
            actions: vec![],
            open_target: None,
            refresh_secs: None,
            notify: None,
            webhook_url: None,
        },
    );
    assert!(bad_img.is_err());

    // Hard sanity guard: payload > 64KB rejected
    let huge = format!("data:image/png;base64,{}", "A".repeat(MAX_WIDGET_PAYLOAD_BYTES + 1024));
    let huge_res = upsert_widget(
        "huge-img",
        UpsertWidgetRequest {
            title: "Huge".into(),
            subtitle: None,
            icon: None,
            hide_header: None,
            surface: None,
            accent: None,
            bg: None,
            bg_end: None,
            sizes: None,
            items: vec![WidgetItem::Image {
                display_id: None,
                data_url: Some(huge),
                url: None,
                caption: None,
                height: None,
            }],
            actions: vec![],
            open_target: None,
            refresh_secs: None,
            notify: None,
            webhook_url: None,
        },
    );
    assert!(huge_res.is_err());

    let _ = std::fs::remove_dir_all(&tmp);
    unsafe { std::env::remove_var("WORLD_HOME"); }
}

#[test]
fn render_widget_ascii_preview_renders_box_and_warnings() {
    let spec = WidgetSpec {
        id: "deploy-box".into(),
        title: "Deploys".into(),
        subtitle: Some("prod".into()),
        icon: Some("bolt.fill".into()),
        hide_header: None,
        surface: None,
        accent: Some("green".into()),
        bg: None,
        bg_end: None,
        sizes: vec![WidgetSize::Medium],
        items: vec![
            make_stat("Healthy", "4/4", Some("100%"), Some("ok")),
            WidgetItem::Progress {
                label: "Rollout".into(),
                value: 0.5,
                detail: Some("2/4".into()),
                tone: None,
                color: None,
            },
            WidgetItem::Status {
                label: "Worker".into(),
                state: "Live".into(),
                detail: Some("us-west".into()),
                tone: Some("ok".into()),
            },
        ],
        actions: vec![WidgetAction {
            id: "redeploy".into(),
            label: "Redeploy".into(),
            icon: None,
            style: Some("primary".into()),
            ask: Some("Redeploy prod".into()),
            open: None,
            run: None,
            payload: None,
        }],
        open_target: None,
        refresh_secs: Some(60),
        notify: None,
        webhook_url: None,
        updated_at_ms: 0,
    };

    let preview = render_widget_ascii_preview(&spec);
    assert!(preview.contains("deploy-box (MEDIUM 4×2)"));
    assert!(preview.contains("Deploys · prod"));
    assert!(preview.contains("4/4  Healthy (100%)"));
    assert!(preview.contains("█"));
    assert!(preview.contains("[ Redeploy ]"));
    assert!(!preview.contains("Warnings"));

    let mut overflow = spec.clone();
    overflow.sizes = vec![WidgetSize::Small];
    overflow.items.push(make_text("extra"));
    let preview_warn = render_widget_ascii_preview(&overflow);
    assert!(preview_warn.contains("SMALL 2×2"));
    assert!(preview_warn.contains("Warnings ("));
    assert!(preview_warn.contains("+1 clipped (small)"));
}

#[test]
fn notification_dedupe_key_replaces_in_place_and_reports_warning() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = std::env::temp_dir().join(format!(
        "world-notify-dedupe-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    unsafe {
        std::env::set_var("WORLD_HOME", &tmp);
    }

    let out1 = push_notification_outcome(NotifyRequest {
        title: "Build".into(),
        body: "Step 1/3".into(),
        source: Some("ci".into()),
        widget_id: None,
        target: None,
        silent: false,
        dedupe_key: Some("ci-run-42".into()),
        webhook_url: None,
    })
    .unwrap();
    assert!(!out1.replaced);
    assert_eq!(out1.notification.dedupe_key.as_deref(), Some("ci-run-42"));
    assert_eq!(out1.delivery.apns_attempted, 0);
    assert!(
        out1.delivery
            .warning
            .as_deref()
            .unwrap_or("")
            .contains("no paired mobile devices registered for push")
    );

    let _other = push_notification_outcome(CreateNotificationRequest {
        title: "Other".into(),
        body: "Unrelated".into(),
        ..Default::default()
    })
    .unwrap();

    let out2 = push_notification_outcome(NotifyRequest {
        title: "Build".into(),
        body: "Step 3/3 passed".into(),
        source: Some("ci".into()),
        widget_id: None,
        target: None,
        silent: false,
        dedupe_key: Some("ci-run-42".into()),
        webhook_url: None,
    })
    .unwrap();
    assert!(out2.replaced);

    let all = list_notifications(None, 50).unwrap();
    assert_eq!(all.len(), 2, "expected 2 notifications after dedupe, got {all:?}");
    let ci_rec = all
        .iter()
        .find(|r| r.dedupe_key.as_deref() == Some("ci-run-42"))
        .expect("deduped record should exist");
    assert_eq!(ci_rec.body, "Step 3/3 passed");

    let _ = std::fs::remove_dir_all(&tmp);
    unsafe {
        std::env::remove_var("WORLD_HOME");
    }
}
