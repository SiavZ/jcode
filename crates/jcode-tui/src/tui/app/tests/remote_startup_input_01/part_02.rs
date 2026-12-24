// Purpose: Check remote catalog replacement, route refetches and local and remote refresh summaries.
// Invariants: Preserve session settings on catalog history replies and refetch missing route detail on demand.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/catalog_activity.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn test_handle_server_event_available_models_updated_replaces_remote_model_catalog() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_available_entries = vec!["old-model".to_string()];
    app.remote_model_options = vec![crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "old-model".to_string(),
        provider: "OldProvider".to_string(),
        api_method: "old-api".to_string(),
        available: false,
        detail: "old".to_string(),
        usage: None,
        cheapness: None,
    }];

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: Some("OpenAI".to_string()),
            provider_model: Some("new-model".to_string()),
            available_models: vec!["new-model".to_string(), "second-model".to_string()],
            available_model_routes: vec![crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "new-model".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            }],
        },
        &mut remote,
    );

    assert!(needs_redraw, "catalog replacement must redraw immediately");
    assert_eq!(
        app.remote_available_entries,
        vec!["new-model".to_string(), "second-model".to_string()]
    );
    assert_eq!(app.remote_model_options.len(), 1);
    assert_eq!(app.remote_model_options[0].model, "new-model");
    assert_eq!(app.remote_model_options[0].provider, "OpenAI");
    assert!(app.remote_model_options[0].available);
    assert_eq!(app.remote_provider_name.as_deref(), Some("OpenAI"));
    assert_eq!(app.remote_provider_model.as_deref(), Some("new-model"));
}

#[test]
fn test_names_only_catalog_update_refetches_routes_when_model_picker_opens() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let route = |provider: &str| crate::provider::ModelRoute {
        model: "glm-5.3".to_string(),
        provider: provider.to_string(),
        api_method: format!("openai-compatible:{provider}"),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
        catalog_metadata: None,
    };

    app.is_remote = true;
    app.remote_available_entries = vec!["glm-5.3".to_string()];
    app.remote_model_options = vec![route("old-gateway")];

    // A new gateway serving an already-listed model id arrives names-only.
    app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: None,
            provider_model: None,
            available_models: vec!["glm-5.3".to_string()],
            available_model_routes: Vec::new(),
        },
        &mut remote,
    );
    assert!(
        !app.take_stale_model_routes_fetch(),
        "idle clients must not fetch the full catalog"
    );

    app.open_model_picker();
    assert!(app.take_stale_model_routes_fetch());
    assert!(
        !app.take_stale_model_routes_fetch(),
        "one fetch per names-only update"
    );

    // The GetModelCatalog reply carries full routes and rebuilds the open picker.
    app.remote_model_routes_stale = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: None,
            provider_model: None,
            available_models: vec!["glm-5.3".to_string()],
            available_model_routes: vec![route("old-gateway"), route("new-gateway")],
        },
        &mut remote,
    );
    assert!(!app.remote_model_routes_stale);
    let picker = app.inline_interactive_state.as_ref().expect("picker open");
    assert!(picker.entries.iter().any(|entry| {
        entry
            .options
            .iter()
            .any(|option| option.provider == "new-gateway")
    }));
}

#[test]
fn test_model_catalog_history_reply_keeps_session_settings() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    let history = |extra: serde_json::Value| {
        let mut event = serde_json::json!({
            "type": "history",
            "id": 1,
            "session_id": "session_catalog_reply",
            "messages": [],
        });
        event
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(event).expect("history fixture")
    };

    app.handle_server_event(
        history(serde_json::json!({
            "server_name": "maple",
            "subagent_model": "glm-5.3",
            "autoreview_enabled": true,
            "compaction_mode": "proactive",
        })),
        &mut remote,
    );
    assert_eq!(app.session.subagent_model.as_deref(), Some("glm-5.3"));
    assert!(app.autoreview_enabled);

    // A mid-session GetModelCatalog reply carries no server identity or settings.
    app.handle_server_event(history(serde_json::json!({})), &mut remote);
    assert_eq!(app.session.subagent_model.as_deref(), Some("glm-5.3"));
    assert_eq!(app.session.autoreview_enabled, Some(true));
    assert!(app.autoreview_enabled);
    assert_eq!(
        app.remote_compaction_mode,
        Some(crate::config::CompactionMode::Proactive)
    );
}

#[test]
fn test_refresh_model_list_command_shows_summary_and_status_notice() {
    let mut app = create_refresh_summary_test_app(crate::provider::ModelCatalogRefreshSummary {
        model_count_before: 12,
        model_count_after: 15,
        models_added: 3,
        models_removed: 0,
        models_added_names: vec![
            "cerebras-fast".to_string(),
            "cerebras-large".to_string(),
            "cerebras-reasoning".to_string(),
        ],
        models_removed_names: Vec::new(),
        route_count_before: 20,
        route_count_after: 29,
        routes_added: 9,
        routes_removed: 0,
        routes_changed: 2,
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut bus_rx = crate::bus::Bus::global().subscribe();
    while bus_rx.try_recv().is_ok() {}

    assert!(super::model_context::handle_model_command(
        &mut app,
        "/refresh-model-list"
    ));

    rt.block_on(async {
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), bus_rx.recv())
                .await
                .expect("timed out waiting for model refresh bus event")
                .expect("bus should stay open");
            let saw_completion = matches!(event, crate::bus::BusEvent::ModelRefreshCompleted(_));
            super::local::handle_bus_event(&mut app, Ok(event));
            if saw_completion {
                break;
            }
        }
    });

    assert_eq!(
        app.status_notice(),
        Some("Model list refreshed: +3 models, +9 routes, ~2 changed".to_string())
    );

    let last = app.display_messages.last().expect("display message");
    assert_eq!(last.role, "system");
    assert!(last.content.contains("Model List Refresh Complete"));
    assert!(last.content.contains("Models: 12 → 15  (+3 / -0)"));
    assert!(last.content.contains("Routes: 20 → 29  (+9 / -0 / ~2)"));
    assert!(last.content.contains("Added models:"));
    assert!(last.content.contains("cerebras-fast"));
    assert!(last.content.contains("cerebras-large"));
    assert!(last.content.contains("cerebras-reasoning"));
    assert!(
        !app.display_messages
            .iter()
            .any(|message| message.role == "background_task")
    );
    assert!(app.background_task_rows_ref().iter().any(|row| {
        row.task_id == "refresh-model-list"
            && row.status == crate::tui::BackgroundTaskRowStatus::Completed
    }));
}

#[test]
fn test_remote_available_models_updated_after_refresh_shows_summary_and_updates_catalog() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.pending_remote_model_refresh_snapshot = Some((
        vec!["old-model".to_string()],
        vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "old-model".to_string(),
            provider: "OpenAI".to_string(),
            api_method: "responses".to_string(),
            available: true,
            detail: "old detail".to_string(),
            usage: None,
            cheapness: None,
        }],
    ));

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::AvailableModelsUpdated {
            provider_name: None,
            provider_model: None,
            available_models: vec!["old-model".to_string(), "new-model".to_string()],
            available_model_routes: vec![
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "old-model".to_string(),
                    provider: "OpenAI".to_string(),
                    api_method: "responses".to_string(),
                    available: true,
                    detail: "new detail".to_string(),
                    usage: None,
                    cheapness: None,
                },
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "new-model".to_string(),
                    provider: "OpenRouter".to_string(),
                    api_method: "chat".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                },
            ],
        },
        &mut remote,
    );

    assert!(
        needs_redraw,
        "model refresh completion must redraw immediately"
    );
    assert_eq!(
        app.status_notice(),
        Some("Model list refreshed: +1 models, +1 routes, ~1 changed".to_string())
    );
    assert_eq!(
        app.remote_available_entries,
        vec!["old-model".to_string(), "new-model".to_string()]
    );
    assert_eq!(app.remote_model_options.len(), 2);
    assert!(app.pending_remote_model_refresh_snapshot.is_none());

    let last = app.display_messages.last().expect("display message");
    assert_eq!(last.role, "system");
    assert!(last.content.contains("Model List Refresh Complete"));
    assert!(last.content.contains("Models: 1 → 2  (+1 / -0)"));
    assert!(last.content.contains("Routes: 1 → 2  (+1 / -0 / ~1)"));
    assert!(last.content.contains("Added models: new-model"));
}

#[path = "catalog_activity.rs"]
mod catalog_activity;

#[path = "picker_route_priority.rs"]
mod picker_route_priority;
