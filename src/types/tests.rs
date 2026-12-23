    use super::*;

    #[test]
    fn step_wait_accepts_ms_and_normalizes_focus_and_expect_window() {
        let steps = parse_steps_json(
            r#"[
                {"op": "wait", "ms": 350},
                {"op": "focus", "window": 12345},
                {"op": "focus", "window": "Chrome"},
                {"op": "expect_window", "query": "Open Files"}
            ]"#,
        )
        .unwrap();
        assert_eq!(steps.len(), 4);
        match &steps[0] {
            Step::Wait { ms, window, ax, .. } => {
                assert_eq!(*ms, Some(350));
                assert!(window.is_none() && ax.is_none());
            }
            other => panic!("expected Step::Wait, got {other:?}"),
        }
        match &steps[1] {
            Step::Focus { id, query } => {
                assert_eq!(*id, Some(12345));
                assert!(query.is_none());
            }
            other => panic!("expected Step::Focus, got {other:?}"),
        }
        match &steps[2] {
            Step::Focus { id, query } => {
                assert!(id.is_none());
                assert_eq!(query.as_deref(), Some("Chrome"));
            }
            other => panic!("expected Step::Focus, got {other:?}"),
        }
        match &steps[3] {
            Step::Expect { window, app } => {
                assert_eq!(window.as_deref(), Some("Open Files"));
                assert!(app.is_none());
            }
            other => panic!("expected Step::Expect, got {other:?}"),
        }
    }

    #[test]
    fn normalizes_click_aliases_and_estimates_dynamic_run_timeout() {
        let steps = parse_steps_json(
            r##"[
                {"op": "double_click", "x": 100, "y": 200},
                {"op": "right_click", "x": 50, "y": 60},
                {"op": "middle_click", "x": 10, "y": 20},
                {"op": "sleep", "ms": 15000},
                {"op": "sleep", "ms": 15000},
                {"op": "web_wait", "selector": "#done", "timeout_ms": 12000}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 6);
        match &steps[0] {
            Step::Click { clicks, button, x, y, .. } => {
                assert_eq!(*clicks, 2);
                assert_eq!(*button, 1);
                assert_eq!(*x, Some(100));
                assert_eq!(*y, Some(200));
            }
            other => panic!("expected double click, got {other:?}"),
        }
        match &steps[1] {
            Step::Click { button, .. } => assert_eq!(*button, 3),
            other => panic!("expected right click, got {other:?}"),
        }
        match &steps[2] {
            Step::Click { button, .. } => assert_eq!(*button, 2),
            other => panic!("expected middle click, got {other:?}"),
        }
        let req = RunRequest {
            steps,
            settle_ms: 550,
            see: true,
            max_width: 1024,
            quality: 78,
            format: ImageFormatKind::Jpeg,
            region: None,
            cursor: false,
            coord_space: CoordSpace::Image,
            coord_width: None,
            coord_height: None,
            expect_window: None,
            expect_app: None,
            yield_human_ms: None,
            continue_on_error: false,
            ax: AxMode::None,
            ax_limit: None,
        };
        let timeout = req.estimated_timeout();
        assert!(timeout.as_secs() >= 55, "expected dynamic timeout >= 55s, got {timeout:?}");
        assert!(timeout.as_secs() <= 180);
    }

    #[test]
    fn unified_v02_ops_and_ax_mode_deserialize() {
        let steps = parse_steps_json(
            r##"[
                {"op": "click", "selector": "#submit"},
                {"op": "click", "id": "cdp:3"},
                {"op": "fill", "selector": "#email", "text": "a@b.com", "enter": true},
                {"op": "fill", "text": "fallback paste"},
                {"op": "paste", "text": ["line1", "line2"], "enter": true},
                {"op": "key", "combo": "space", "ms": 400},
                {"op": "wait", "selector": "#done", "timeout_ms": 2500}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 7);
        assert!(matches!(&steps[0], Step::WebClick { selector } if selector == "#submit"));
        assert!(matches!(&steps[1], Step::Press { id: Some(id), .. } if id == "cdp:3"));
        assert!(matches!(&steps[2], Step::WebFill { selector, text, enter: true } if selector == "#email" && text == "a@b.com"));
        assert!(matches!(&steps[3], Step::Paste { text, enter: false } if text == "fallback paste"));
        let ax_fill_steps = parse_steps_json(
            r##"[
                {"op": "fill", "id": "ax-12345678", "text": "32"},
                {"op": "fill", "query": "Quantity", "value": "64", "enter": true}
            ]"##,
        )
        .unwrap();
        assert!(matches!(&ax_fill_steps[0], Step::AxFill { id: Some(id), text, enter: false, .. } if id == "ax-12345678" && text == "32"));
        assert!(matches!(&ax_fill_steps[1], Step::AxFill { query: Some(q), text, enter: true, .. } if q == "Quantity" && text == "64"));
        assert!(matches!(&steps[4], Step::PasteLines { lines, enter: true, .. } if lines.len() == 2));
        assert!(matches!(&steps[5], Step::KeyHold { key, ms: 400 } if key == "space"));
        assert!(matches!(&steps[6], Step::WebWait { selector, timeout_ms: 2500 } if selector == "#done"));

        assert_eq!(serde_json::from_str::<AxMode>("false").unwrap(), AxMode::None);
        assert_eq!(serde_json::from_str::<AxMode>("true").unwrap(), AxMode::Full);
        assert_eq!(serde_json::from_str::<AxMode>(r#""diff""#).unwrap(), AxMode::Diff);
    }

    #[test]
    fn fill_and_web_fill_accept_value_alias() {
        let steps = parse_steps_json(
            r##"[
                {"op": "fill", "selector": "#email", "value": "devin@example.com", "enter": true},
                {"op": "web_fill", "selector": "#name", "value": "Alice"},
                {"op": "fill", "value": "focused-value"},
                {"op": "paste", "value": "pasted-value"},
                {"op": "type", "value": "typed-value"}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 5);
        assert!(matches!(&steps[0], Step::WebFill { selector, text, enter: true } if selector == "#email" && text == "devin@example.com"));
        assert!(matches!(&steps[1], Step::WebFill { selector, text, enter: false } if selector == "#name" && text == "Alice"));
        assert!(matches!(&steps[2], Step::Paste { text, enter: false } if text == "focused-value"));
        assert!(matches!(&steps[3], Step::Paste { text, enter: false } if text == "pasted-value"));
        assert!(matches!(&steps[4], Step::Type { text, enter: false } if text == "typed-value"));
    }

    #[test]
    fn open_step_tolerates_numeric_and_bool_wait_and_rect_rejects_sentinels() {
        let steps = parse_steps_json(
            r##"[
                {"op": "open", "target": "http://127.0.0.1:4192/?r=2", "wait": 3000},
                {"op": "open", "target": "https://example.com", "wait": true},
                {"op": "open", "target": "https://example.com", "wait": false},
                {"op": "open", "target": "/tmp/doc.txt", "wait": 1500}
            ]"##,
        )
        .unwrap();
        assert_eq!(steps.len(), 4);
        assert!(matches!(
            &steps[0],
            Step::Open { target, wait: Some(w), timeout_ms: 3000, .. }
                if target == "http://127.0.0.1:4192/?r=2" && w == "__url__"
        ));
        assert!(matches!(
            &steps[1],
            Step::Open { wait: Some(w), .. } if w == "__url__"
        ));
        assert!(matches!(&steps[2], Step::Open { wait: None, .. }));
        assert!(matches!(
            &steps[3],
            Step::Open { wait: None, timeout_ms: 1500, .. }
        ));

        assert!(Rect { x: 10, y: 20, w: 100, h: 40 }.is_valid());
        assert!(!Rect { x: i32::MIN, y: i32::MIN, w: 100, h: 40 }.is_valid());
        assert!(!Rect { x: 0, y: 0, w: 0, h: 40 }.is_valid());
    }
