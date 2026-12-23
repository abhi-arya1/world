use super::*;
use super::spec::default_sizes;
use crate::config::TEST_ENV_LOCK as ENV_LOCK;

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
            accent: Some("green".into()),
            sizes: None,
            items: vec![
                WidgetItem::Stat {
                    label: "Healthy".into(),
                    value: "4/4".into(),
                    delta: Some("100%".into()),
                    tone: Some("ok".into()),
                },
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
        },
    )
    .unwrap();

    assert_eq!(spec.id, "deploy-status");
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

    for size in ["small", "medium", "large"] {
        assert!(
            schema["size_budgets"][size].is_object(),
            "missing size budget for {size}"
        );
        let ex = &schema["examples"][size];
        assert!(ex.is_object(), "missing example for {size}");

        let req: UpsertWidgetRequest =
            serde_json::from_value(ex.clone()).expect("example should deserialize");
        let spec = WidgetSpec {
            id: format!("example-{size}"),
            title: req.title,
            subtitle: req.subtitle,
            icon: req.icon,
            accent: req.accent,
            sizes: req.sizes.unwrap_or_else(default_sizes),
            items: req.items,
            actions: req.actions,
            open_target: req.open_target,
            refresh_secs: req.refresh_secs,
            notify: req.notify,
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
    assert_eq!(kinds, vec!["stat", "row", "list", "status", "progress", "text"]);
}

#[test]
fn validate_widget_spec_catches_budget_and_field_errors() {
    let bad = WidgetSpec {
        id: "bad-widget".into(),
        title: "This title is way too long for a small iOS widget card".into(),
        subtitle: None,
        icon: None,
        accent: Some("neon-pink".into()),
        sizes: vec![WidgetSize::Small],
        items: vec![
            WidgetItem::Stat {
                label: "A".into(),
                value: "1".into(),
                delta: None,
                tone: None,
            },
            WidgetItem::Progress {
                label: "Build".into(),
                value: 1.5,
                detail: None,
            },
            WidgetItem::List {
                heading: None,
                items: vec!["1".into(), "2".into(), "3".into(), "4".into()],
            },
            WidgetItem::Text {
                text: "overflow fourth item".into(),
                muted: None,
            },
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
        updated_at_ms: 0,
    };

    let warnings = validate_widget_spec(&bad);
    assert!(warnings.iter().any(|w| w.contains("accent")));
    assert!(warnings.iter().any(|w| w.contains("refresh_secs")));
    assert!(warnings.iter().any(|w| w.contains("title is")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small budget of 3")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small budget of 2")));
    assert!(warnings.iter().any(|w| w.contains("outside 0.0..=1.0")));
    assert!(warnings.iter().any(|w| w.contains("exceeding small limit of 3")));
    assert!(warnings.iter().any(|w| w.contains("id must not be empty")));
    assert!(warnings.iter().any(|w| w.contains("duplicate action id 'dup'")));
    assert!(warnings.iter().any(|w| w.contains("unknown style")));
    assert!(warnings.iter().any(|w| w.contains("no ask/open/run/payload")));
}

#[test]
fn render_widget_ascii_preview_renders_box_and_warnings() {
    let spec = WidgetSpec {
        id: "deploy-box".into(),
        title: "Deploys".into(),
        subtitle: Some("prod".into()),
        icon: Some("bolt.fill".into()),
        accent: Some("green".into()),
        sizes: vec![WidgetSize::Medium],
        items: vec![
            WidgetItem::Stat {
                label: "Healthy".into(),
                value: "4/4".into(),
                delta: Some("100%".into()),
                tone: Some("ok".into()),
            },
            WidgetItem::Progress {
                label: "Rollout".into(),
                value: 0.5,
                detail: Some("2/4".into()),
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
    overflow.items.push(WidgetItem::Text {
        text: "extra".into(),
        muted: None,
    });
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
