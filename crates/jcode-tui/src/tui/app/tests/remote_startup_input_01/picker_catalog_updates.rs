// Purpose: Exercise provider discovery and replacement of post-login loading state.
// Invariants: Invalidate tiers only for identity changes and leave duplicate catalog snapshots alone.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_catalog_updates.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_model_picker_includes_copilot_models_in_remote_mode() {
    // Temp home: opening the picker with empty remote_model_options hydrates
    // the persisted remote catalog cache, so a shared test home lets routes
    // written by other tests leak into this picker.
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models_with_copilot(&mut app);

        app.open_model_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should be open");

        let model_names: Vec<&str> = picker.entries.iter().map(|m| m.name.as_str()).collect();

        // One row per model and route: reasoning levels are picked in a
        // second step, never listed as "name (effort)" rows.
        let has_model = |model: &str| model_names.contains(&model);
        assert!(
            !model_names.iter().any(|name| name.ends_with(')')),
            "no effort-suffixed rows, got: {:?}",
            model_names
        );
        assert!(
            has_model("claude-opus-4.6"),
            "picker should contain copilot model claude-opus-4.6, got: {:?}",
            model_names
        );
        assert!(
            has_model("gemini-3-pro-preview"),
            "picker should contain copilot model gemini-3-pro-preview, got: {:?}",
            model_names
        );
        assert!(
            has_model("grok-code-fast-1"),
            "picker should contain copilot model grok-code-fast-1, got: {:?}",
            model_names
        );
    });
}

#[test]
fn test_available_models_updated_event_surfaces_authed_provider_in_remote_model_picker() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: Some("Copilot".to_string()),
            provider_model: Some("claude-opus-4.6".to_string()),
            available_models: vec![
                "claude-opus-4.6".to_string(),
                "grok-code-fast-1".to_string(),
            ],
            available_model_routes: vec![
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "claude-opus-4.6".to_string(),
                    provider: "Copilot".to_string(),
                    api_method: "copilot".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                },
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "grok-code-fast-1".to_string(),
                    provider: "Copilot".to_string(),
                    api_method: "copilot".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                },
            ],
        },
        &mut remote,
    );

    app.open_model_picker();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");

    let copilot_entry = picker
        .entries
        .iter()
        .find(|entry| entry.name == "claude-opus-4.6")
        .expect("copilot model should be shown after AvailableModelsUpdated");

    assert!(
        picker
            .entries
            .iter()
            .any(|entry| entry.name == "grok-code-fast-1"),
        "all auth-updated remote models should appear in /model"
    );
    assert!(copilot_entry.options.iter().any(|route| {
        route.provider == "Copilot" && route.api_method == "copilot" && route.available
    }));
}

#[test]
fn test_catalog_snapshot_invalidates_service_tiers_only_when_identity_changes() {
    for (provider, model, should_clear) in [
        ("openai", "gpt-6-astra", false),
        ("openai", "gpt-6.1-sol", true),
        ("jcode", "gpt-6-astra", true),
    ] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-6-astra".into());
        app.remote_available_service_tiers = Some(vec!["priority".into()]);

        app.replace_remote_model_catalog_snapshot(jcode_provider_core::ModelCatalogSnapshot::new(
            Some(provider.into()),
            Some(model.into()),
            vec![],
            vec![],
        ));

        assert_eq!(
            app.remote_available_service_tiers.is_none(),
            should_clear,
            "provider={provider}, model={model}"
        );
    }
}

#[test]
fn test_duplicate_available_models_updated_event_is_a_no_op() {
    // Temp home: handling the event persists the remote catalog cache, which
    // must not leak into other tests that hydrate from a shared test home.
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        app.is_remote = true;
        let event = || crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: Some("Copilot".to_string()),
            provider_model: Some("claude-opus-4.6".to_string()),
            available_models: vec!["claude-opus-4.6".to_string()],
            available_model_routes: vec![crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-opus-4.6".to_string(),
                provider: "Copilot".to_string(),
                api_method: "copilot".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            }],
        };

        let first_redraw = app.handle_server_event(event(), &mut remote);
        assert!(first_redraw, "first catalog update should request a redraw");
        let generation_after_first = app.remote_model_catalog_generation;

        // Shared-server bus chatter redelivers identical catalog snapshots to
        // every connected client. A byte-identical follow-up must not
        // invalidate caches, bump the generation, or request a redraw (that
        // starved the input line).
        let second_redraw = app.handle_server_event(event(), &mut remote);
        assert!(
            !second_redraw,
            "duplicate catalog update must not request a redraw"
        );
        assert_eq!(
            app.remote_model_catalog_generation, generation_after_first,
            "duplicate catalog update must not bump the catalog generation"
        );
    });
}

#[test]
fn test_remote_final_catalog_replaces_post_login_loading_state_in_place() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_model = Some("gpt-5.4".to_string());
    app.remote_available_entries = vec!["gpt-5.4".to_string()];
    app.remote_model_options = vec![crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "gpt-5.4".to_string(),
        provider: "OpenAI".to_string(),
        api_method: "openai-oauth".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }];
    app.auth_catalog_refresh_pending = true;
    app.open_model_picker();

    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(
        picker.entries[0].options[0]
            .detail
            .contains("updating model list")
    );

    app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: Some("Anthropic".to_string()),
            provider_model: Some("claude-opus-4.6".to_string()),
            available_models: vec!["claude-opus-4.6".to_string()],
            available_model_routes: vec![crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-opus-4.6".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "anthropic-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            }],
        },
        &mut remote,
    );

    assert!(
        app.auth_catalog_refresh_pending,
        "an intermediate catalog snapshot must not release queued prompts"
    );
    assert!(
        app.inline_interactive_state.as_ref().unwrap().entries[0].options[0]
            .detail
            .contains("updating model list")
    );

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("catalog_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: "**Model ready:** `claude-opus-4.6`\nAnthropic catalog changed: models +1/-0, routes +1/-0/~0. Use `/model`.".to_string(),
        },
        &mut remote,
    );

    assert!(!app.auth_catalog_refresh_pending);
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("server catalog should replace loading picker");
    assert!(
        picker
            .entries
            .iter()
            .any(|entry| entry.name.starts_with("claude-opus-4.6")),
        "fresh Anthropic model should replace the loading state"
    );
    assert!(!picker.entries.iter().any(|entry| {
        entry
            .options
            .iter()
            .any(|option| option.detail.contains("updating model list"))
    }));
}
