// Purpose: Exercise managed-session fallback, macOS command validation and fresh handoff targeting.
// Invariants: Reject sentinels, nested or ambiguous commands and missing creation metadata before reusing a tab.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_tests/targeting.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::super::firefox::recover_slow_navigation;
use super::*;

#[test]
fn missing_managed_session_allows_only_metadata_creation_or_concrete_scope() {
    for action in ["newSession", "listTabs"] {
        assert!(require_safe_bridge_session_fallback(action, &json!({})).is_ok());
    }
    for action in [
        "evaluate",
        "click",
        "navigate",
        "getContent",
        "uploadFile",
        "getInteractables",
        "fillForm",
        "waitFor",
        "scroll",
        "screenshot",
        "listFrames",
        "getActiveTab",
        "setActiveTab",
    ] {
        assert!(
            require_safe_bridge_session_fallback(action, &json!({"tabId":123})).is_ok(),
            "{action}"
        );
        assert!(
            require_safe_bridge_session_fallback(action, &json!({"windowId":456})).is_ok(),
            "{action}"
        );
        let error = require_safe_bridge_session_fallback(action, &json!({})).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Refusing unscoped browser action"),
            "{action}: {error}"
        );
    }
}

#[test]
fn missing_managed_session_rejects_current_sentinels_and_malformed_scope() {
    for value in [
        json!(-2),
        json!(-1),
        json!(0),
        Value::Null,
        json!("123"),
        json!(1.5),
        json!(true),
        json!(i64::MAX),
    ] {
        for key in ["tabId", "windowId"] {
            let params = json!({(key):value.clone()});
            assert!(
                require_safe_bridge_session_fallback("getContent", &params).is_err(),
                "{params}"
            );
            assert!(
                require_safe_bridge_session_fallback("click", &params).is_err(),
                "{params}"
            );
        }
    }
    // Snake-case raw params are not the bridge's actual target fields.
    assert!(require_safe_bridge_session_fallback("evaluate", &json!({"tab_id":123})).is_err());
    assert!(require_safe_bridge_session_fallback("navigate", &json!({"newTab":true})).is_err());
    assert!(
        require_safe_bridge_session_fallback("click", &json!({"tabId":-1,"windowId":123})).is_err()
    );
    assert!(
        require_safe_bridge_session_fallback("getContent", &json!({"tabId":123,"windowId":-2}))
            .is_err()
    );
}

#[test]
fn missing_managed_session_rejects_composite_unknown_and_fork_routed_commands() {
    let batch = json!({"tabId":123,"commands":[{"action":"click","params":{"selector":"#x"}}]});
    for action in [
        "batch",
        "executeBatch",
        "parallel",
        "fork",
        "scout",
        "unknownRawCommand",
        "closeTab",
    ] {
        assert!(
            require_safe_bridge_session_fallback(action, &batch).is_err(),
            "{action}"
        );
    }
    for fork in [json!("other"), json!("unknown"), Value::Null] {
        for action in ["click", "evaluate", "getContent", "listTabs", "newSession"] {
            assert!(
                require_safe_bridge_session_fallback(action, &json!({"tabId":123,"fork":fork}))
                    .is_err(),
                "{action}"
            );
        }
    }
}

#[test]
fn macos_bridge_page_commands_require_tab_scope() {
    for action in [
        "navigate",
        "getContent",
        "getInteractables",
        "evaluate",
        "click",
        "type",
        "fillForm",
        "waitFor",
        "scroll",
        "listFrames",
        "setActiveTab",
    ] {
        for id in [1, i32::MAX] {
            assert!(require_safe_macos_bridge_command(action, &json!({"tabId":id})).is_ok());
        }
        for params in [json!({}), json!({"windowId":123}), json!({"tab_id":123})] {
            assert!(
                require_safe_macos_bridge_command(action, &params).is_err(),
                "{action}: {params}"
            );
        }
    }
}

#[test]
fn macos_bridge_rejects_raw_upload_even_with_tab_scope() {
    let input: BrowserInput = serde_json::from_value(json!({
        "action":"provider_command", "provider_action":"uploadFile",
        "params":{"tabId":123,"windowId":456,"path":"/nonexistent-audit-upload","selector":"input"}
    }))
    .unwrap();
    let (action, params, _) = bridge_request(&input.action, &input).unwrap();
    assert!(require_safe_macos_bridge_command(&action, &params).is_err());
}

#[test]
fn macos_bridge_denies_capture_even_with_explicit_tab() {
    for action in ["screenshot", "uploadFile"] {
        assert!(macos_bridge_params_json(action, json!({"tabId":123})).is_err());
    }
}

#[test]
fn macos_bridge_serializes_creation_without_implicit_content() {
    for params in [
        Value::Null,
        json!({}),
        json!({"returnContent":true}),
        json!({"returnContent":false}),
    ] {
        let outgoing: Value =
            serde_json::from_str(&macos_bridge_params_json("newSession", params).unwrap()).unwrap();
        assert_eq!(outgoing["returnContent"], false);
    }
    let params = json!({"tabId":123,"format":"text"});
    let outgoing: Value =
        serde_json::from_str(&macos_bridge_params_json("getContent", params.clone()).unwrap())
            .unwrap();
    assert_eq!(outgoing, params);
}

#[test]
fn macos_bridge_serialization_rejects_malformed_and_nested_creators() {
    for action in ["newSession", "newWindow"] {
        for params in [
            json!([]),
            json!(""),
            json!(false),
            json!(1),
            json!({"commands":[]}),
            json!({"params":{"action":"getContent"}}),
            json!({"fork":null}),
            json!({"url":{"command":"getContent"}}),
            json!({"returnContent":[]}),
            json!({"batch":[]}),
        ] {
            assert!(macos_bridge_params_json(action, params).is_err());
        }
    }
}

#[test]
fn macos_bridge_metadata_rejects_nested_and_unknown_options() {
    for action in ["listTabs", "getActiveTab"] {
        for params in [
            json!({"commands":[]}),
            json!({"params":{"tabId":123}}),
            json!({"retarget":123}),
            json!({"fork":null}),
            json!({"url":"about:blank"}),
        ] {
            assert!(macos_bridge_params_json(action, params).is_err());
        }
        for params in [Value::Null, json!({}), json!({"tabId":123,"windowId":456})] {
            assert!(macos_bridge_params_json(action, params).is_ok());
        }
    }
}

#[test]
fn macos_bridge_rejects_malformed_ids() {
    for value in [
        json!(-2),
        json!(-1),
        json!(0),
        Value::Null,
        json!("123"),
        json!(1.5),
        json!(true),
        json!([]),
        json!({}),
        json!(i64::MAX),
    ] {
        for action in ["getContent", "click"] {
            assert!(require_safe_macos_bridge_command(action, &json!({"tabId":value})).is_err());
            assert!(
                require_safe_macos_bridge_command(action, &json!({"tabId":123,"windowId":value}))
                    .is_err()
            );
        }
    }
}

#[test]
fn macos_bridge_allows_only_known_creation_and_metadata_without_tab_scope() {
    for action in ["newSession", "newWindow", "listTabs", "getActiveTab"] {
        assert!(require_safe_macos_bridge_command(action, &json!({})).is_ok());
    }
}

#[test]
fn macos_bridge_rejects_composites_unknown_commands_and_fork_even_with_tab_scope() {
    for action in [
        "batch",
        "executeBatch",
        "parallel",
        "fork",
        "scout",
        "unknownRawCommand",
        "closeTab",
    ] {
        assert!(
            require_safe_macos_bridge_command(action, &json!({"tabId":123,"commands":[]})).is_err()
        );
    }
    for action in [
        "getContent",
        "click",
        "newSession",
        "newWindow",
        "listTabs",
        "getActiveTab",
    ] {
        for fork in [json!("other"), json!(false), Value::Null] {
            assert!(
                require_safe_macos_bridge_command(action, &json!({"tabId":123,"fork":fork}))
                    .is_err()
            );
        }
        for params in [Value::Null, json!([]), json!("invalid")] {
            assert!(require_safe_macos_bridge_command(action, &params).is_err());
        }
    }
}

#[test]
fn open_defaults_to_new_tab_unless_targeted_or_explicitly_reused() {
    for (tab_id, new_tab, expected) in [
        (None, None, true),
        (Some(7), None, false),
        (None, Some(false), false),
        (Some(7), Some(true), true),
    ] {
        let input = BrowserInput {
            action: "open".into(),
            url: Some("https://example.com".into()),
            tab_id,
            new_tab,
            ..Default::default()
        };
        let (_, params, _) = bridge_request("open", &input).unwrap();
        assert_eq!(params["newTab"], expected);
    }
}

#[test]
fn fresh_handoff_replaces_stale_tab_window_and_frame() {
    let mut input = BrowserInput {
        tab_id: Some(7),
        window_id: Some(8),
        frame_id: Some(9),
        all_frames: Some(true),
        new_tab: Some(true),
        ..Default::default()
    };
    bind_created_handoff_tab(&mut input, Some(&json!({"tabId": 42, "windowId": 43}))).unwrap();
    assert_eq!(input.tab_id, Some(42));
    assert_eq!(input.window_id, Some(43));
    assert_eq!(input.frame_id, Some(0));
    assert_eq!(input.all_frames, Some(false));
    assert_eq!(input.new_tab, Some(false));
}

#[test]
fn fresh_handoff_never_falls_back_to_old_tab_on_invalid_response() {
    for result in [None, Some(json!({})), Some(json!({"tabId": "42"}))] {
        let mut input = BrowserInput {
            tab_id: Some(7),
            ..Default::default()
        };
        assert!(bind_created_handoff_tab(&mut input, result.as_ref()).is_err());
    }
}

struct FreshTabProvider;

#[async_trait]
impl BrowserProvider for FreshTabProvider {
    fn id(&self) -> &'static str {
        "test"
    }
    fn supported_browsers(&self) -> &'static [&'static str] {
        &["auto"]
    }
    async fn status(&self, _: &ToolContext) -> Result<ToolOutput> {
        unreachable!()
    }
    async fn setup(&self) -> Result<ToolOutput> {
        unreachable!()
    }
    async fn ensure_ready(&self) -> Result<Option<String>> {
        Ok(None)
    }
    async fn execute(
        &self,
        action: &str,
        input: &BrowserInput,
        _: &ToolContext,
    ) -> Result<ToolOutput> {
        assert_eq!(action, "new_tab");
        assert_eq!(input.url.as_deref(), Some("https://example.com"));
        assert_eq!(input.tab_id, None);
        assert_eq!(input.frame_id, None);
        Ok(ToolOutput::new("created").with_metadata(json!({"tabId": 42, "windowId": 43})))
    }
}

#[tokio::test]
async fn handoff_creates_and_binds_fresh_tab_in_one_call() {
    let ctx = ToolContext {
        session_id: "fresh-tab-test".into(),
        message_id: "m".into(),
        tool_call_id: "t".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    };
    for (tab_id, new_tab, expected) in [
        (Some(7), Some(true), 42),
        (None, None, 42),
        (Some(7), None, 7),
    ] {
        let mut input = BrowserInput {
            action: "handoff".into(),
            goal: Some("Read the page".into()),
            url: Some("https://example.com".into()),
            tab_id,
            new_tab,
            frame_id: Some(9),
            ..Default::default()
        };
        prepare_handoff_tab(&FreshTabProvider, &mut input, &ctx)
            .await
            .unwrap();
        assert_eq!(input.tab_id, Some(expected));
    }
    let mut invalid = BrowserInput {
        new_tab: Some(true),
        ..Default::default()
    };
    assert!(
        prepare_handoff_tab(&FreshTabProvider, &mut invalid, &ctx)
            .await
            .is_err()
    );
    assert!(
        recover_slow_navigation(
            &json!({"newTab": true, "tabId": 7, "url": "https://example.com"}),
            None,
            &ctx,
        )
        .await
        .is_none()
    );
}
