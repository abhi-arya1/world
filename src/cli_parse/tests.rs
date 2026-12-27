    use std::time::Duration;

    use super::*;
    use crate::types::Step;

    #[test]
    fn parse_duration_handles_units_and_compat() {
        assert_eq!(parse_duration("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_duration("1h").unwrap(), Duration::from_secs(3600));
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert_eq!(parse_duration("45").unwrap(), Duration::from_secs(45));
        assert_eq!(parse_duration("  150MS ").unwrap(), Duration::from_millis(150));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("abc").is_err());
        assert!(parse_duration("-5s").is_err());
    }

    #[test]
    fn split_step_tokens_respects_quotes_and_escapes() {
        assert_eq!(
            split_step_tokens("@e4 'hello world' --enter"),
            vec!["@e4", "hello world", "--enter"]
        );
        assert_eq!(
            split_step_tokens(r#""Search box" "foo \"bar\"" --enter"#),
            vec!["Search box", r#"foo "bar""#, "--enter"]
        );
        assert_eq!(
            split_step_tokens("text:'Sign in' 10s"),
            vec!["text:Sign in", "10s"]
        );
        assert_eq!(split_step_tokens("  ''  "), vec![""]);
    }

    #[test]
    fn parse_step_dsl_semantic_forms() {
        // press @e12 / ax-123 / "Save"
        match parse_step_dsl("press @e12").unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id.as_deref(), Some("e12"));
                assert_eq!(query, None);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("press ax-123").unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id.as_deref(), Some("ax-123"));
                assert_eq!(query, None);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"press "Save Changes""#).unwrap() {
            Step::Press { id, query, .. } => {
                assert_eq!(id, None);
                assert_eq!(query.as_deref(), Some("Save Changes"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        // click @e12 / click "Sign in" / click X Y
        match parse_step_dsl("click @e12 double").unwrap() {
            Step::Click { x, y, id, text, clicks, .. } => {
                assert_eq!((x, y), (None, None));
                assert_eq!(id.as_deref(), Some("e12"));
                assert_eq!(text, None);
                assert_eq!(clicks, 2);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"click "Sign in""#).unwrap() {
            Step::Click { x, y, id, text, .. } => {
                assert_eq!((x, y), (None, None));
                assert_eq!(id, None);
                assert_eq!(text.as_deref(), Some("Sign in"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        // fill @e4 'hello world' --enter / fill "Search" "query" --enter
        match parse_step_dsl("fill @e4 'hello world' --enter").unwrap() {
            Step::AxFill { id, query, text, enter, .. } => {
                assert_eq!(id.as_deref(), Some("e4"));
                assert_eq!(query, None);
                assert_eq!(text, "hello world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl(r#"fill "Search" "rust world" --enter"#).unwrap() {
            Step::AxFill { id, query, text, enter, .. } => {
                assert_eq!(id, None);
                assert_eq!(query.as_deref(), Some("Search"));
                assert_eq!(text, "rust world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // type / paste with --enter
        match parse_step_dsl("type 'hello world' --enter").unwrap() {
            Step::Type { text, enter } => {
                assert_eq!(text, "hello world");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("paste 'copied text' --enter").unwrap() {
            Step::Paste { text, enter } => {
                assert_eq!(text, "copied text");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }
        // legacy unquoted paste_enter still works
        match parse_step_dsl("paste_enter z = sin(x) + cos(y)").unwrap() {
            Step::Paste { text, enter } => {
                assert_eq!(text, "z = sin(x) + cos(y)");
                assert!(enter);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // wait text / window / ax / settle
        match parse_step_dsl("wait text:'Sign in' 10s").unwrap() {
            Step::Wait { ax, window, timeout_ms, .. } => {
                assert_eq!(ax.as_deref(), Some("Sign in"));
                assert_eq!(window, None);
                assert_eq!(timeout_ms, 10_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait window:'Chrome' 5s").unwrap() {
            Step::Wait { window, ax, timeout_ms, .. } => {
                assert_eq!(window.as_deref(), Some("Chrome"));
                assert_eq!(ax, None);
                assert_eq!(timeout_ms, 5_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait ax:'Submit'").unwrap() {
            Step::Wait { ax, timeout_ms, .. } => {
                assert_eq!(ax.as_deref(), Some("Submit"));
                assert_eq!(timeout_ms, 12_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait settle 2s").unwrap() {
            Step::Settle { max_ms } => assert_eq!(max_ms, 2_000),
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait 400ms").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 400),
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("wait 2s").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 2_000),
            other => panic!("unexpected: {other:?}"),
        }

        // key-hold and sleep with duration units
        match parse_step_dsl("key-hold space 300ms").unwrap() {
            Step::KeyHold { key, ms } => {
                assert_eq!(key, "space");
                assert_eq!(ms, 300);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("sleep 2s").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 2_000),
            other => panic!("unexpected: {other:?}"),
        }
        match parse_step_dsl("sleep 250").unwrap() {
            Step::Sleep { ms } => assert_eq!(ms, 250),
            other => panic!("unexpected: {other:?}"),
        }
    }

