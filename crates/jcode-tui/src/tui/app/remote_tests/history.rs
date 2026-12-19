// Purpose: Exercise prompt history switches, running task reconciliation and model speed capabilities.
// Invariants: Keep session-specific prompts and service tiers isolated while retaining valid startup state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn prompt_history_server_event_orders_keep_sessions_isolated() {
    for session_id_first in [false, true] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.auto_server_reload = false;
        app.remote_session_id = Some("recall-event-source".to_string());
        app.replace_display_messages(vec![crate::tui::app::remote::DisplayMessage::user(
            "source prompt",
        )]);
        app.suspend_prompt_history_for_switch();
        assert!(app.merged_prompt_history().is_empty());

        if session_id_first {
            app.handle_server_event(
                ServerEvent::SessionId {
                    session_id: "recall-event-target".to_string(),
                },
                &mut remote,
            );
            assert!(app.merged_prompt_history().is_empty());
        }
        let mut history = startup_history("recall-event-target");
        if let ServerEvent::History { messages, .. } = &mut history {
            messages.push(crate::protocol::HistoryMessage {
                role: "user".to_string(),
                content: "target prompt".to_string(),
                tool_calls: None,
                tool_data: None,
                response_stats: None,
            });
        }
        app.handle_server_event(history, &mut remote);
        assert_eq!(app.merged_prompt_history(), vec!["target prompt"]);
        app.handle_server_event(
            ServerEvent::SessionId {
                session_id: "recall-event-target".to_string(),
            },
            &mut remote,
        );
        assert_eq!(app.merged_prompt_history(), vec!["target prompt"]);
        app.handle_server_event(
            ServerEvent::SessionId {
                session_id: "recall-event-source".to_string(),
            },
            &mut remote,
        );
        assert_eq!(app.merged_prompt_history(), vec!["source prompt"]);
    }
}

#[test]
fn prompt_history_clear_request_hides_old_session_before_server_reply() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    app.remote_session_id = Some("recall-clear-source".to_string());
    remote.mark_history_loaded();
    app.replace_display_messages(vec![crate::tui::app::remote::DisplayMessage::user(
        "old session prompt",
    )]);
    app.input = "/clear".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert!(app.merged_prompt_history().is_empty());
    app.handle_server_event(
        ServerEvent::SessionId {
            session_id: "recall-clear-target".to_string(),
        },
        &mut remote,
    );
    assert!(app.merged_prompt_history().is_empty());
}

#[test]
fn startup_send_state_is_not_preserved_for_real_session_switch() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    app.remote_session_id = Some("previous-session".to_string());
    app.input = "Start the fork immediately".to_string();
    app.submit_input_on_startup = true;
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    rt.block_on(process_remote_followups(&mut app, &mut remote));
    assert!(app.current_message_id.is_some());
    assert!(app.is_processing);

    handle_server_event(&mut app, startup_history("different-session"), &mut remote);

    assert!(!app.is_processing);
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.processing_started.is_none());
    assert!(matches!(app.status, crate::tui::ProcessingStatus::Idle));
}

#[test]
fn attaching_seeds_rows_for_the_sessions_running_background_shells() {
    let session_id = crate::id::new_id("ses_attach_bg");
    let manager = crate::background::global();
    let info = manager.reserve_task_info();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(manager.register_detached_task(
        &info,
        "bash",
        Some("sleep 600".to_string()),
        &session_id,
        std::process::id(),
        &chrono::Utc::now().to_rfc3339(),
        true,
        false,
    ));
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_server_reload = false;
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    handle_server_event(&mut app, startup_history(&session_id), &mut remote);
    let rows = app.background_task_rows_ref().to_vec();
    let _ = std::fs::remove_file(manager.status_path_for(&info.task_id));
    let _ = std::fs::remove_file(manager.output_path_for(&info.task_id));

    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].task_id, info.task_id);
    assert_eq!(rows[0].status, crate::tui::BackgroundTaskRowStatus::Running);
}

/// A fresh client can learn its session id before the first History; that
/// first History must still seed the session's running shells.
#[test]
fn fresh_client_that_knows_its_session_still_seeds_running_shells() {
    let session_id = crate::id::new_id("ses_fresh_bg");
    let manager = crate::background::global();
    let info = manager.reserve_task_info();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(manager.register_detached_task(
        &info,
        "bash",
        Some("sleep 600".to_string()),
        &session_id,
        std::process::id(),
        &chrono::Utc::now().to_rfc3339(),
        true,
        false,
    ));
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_server_reload = false;
    app.remote_session_id = Some(session_id.clone());
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    handle_server_event(&mut app, startup_history(&session_id), &mut remote);
    let rows = app.background_task_rows_ref().to_vec();
    let _ = std::fs::remove_file(manager.status_path_for(&info.task_id));
    let _ = std::fs::remove_file(manager.output_path_for(&info.task_id));

    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].task_id, info.task_id);
}

/// Reattaching to the same session reconciles the rows it shows: one that
/// finished is no longer shown as running, and one whose status file was
/// cleaned up while the client was away is dropped. It does not rescan the
/// task directory, so a task started while away gets no row yet.
#[test]
fn reattaching_to_the_same_session_reconciles_background_rows() {
    let session_id = crate::id::new_id("ses_reattach_bg");
    let manager = crate::background::global();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let register = |label: &str| {
        let info = manager.reserve_task_info();
        rt.block_on(manager.register_detached_task(
            &info,
            "bash",
            Some(label.to_string()),
            &session_id,
            std::process::id(),
            &chrono::Utc::now().to_rfc3339(),
            true,
            false,
        ));
        info
    };
    let finished = register("finishes while away");
    let cleaned = register("finishes and is cleaned up while away");
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_server_reload = false;
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    handle_server_event(&mut app, startup_history(&session_id), &mut remote);
    assert_eq!(app.background_task_rows_ref().len(), 2);

    let started = register("starts while away");
    let status_path = manager.status_path_for(&finished.task_id);
    let mut status: crate::background::TaskStatusFile =
        serde_json::from_str(&std::fs::read_to_string(&status_path).unwrap()).unwrap();
    status.status = crate::bus::BackgroundTaskStatus::Completed;
    std::fs::write(&status_path, serde_json::to_string(&status).unwrap()).unwrap();
    std::fs::remove_file(manager.status_path_for(&cleaned.task_id)).unwrap();
    handle_server_event(&mut app, startup_history(&session_id), &mut remote);
    let rows = app.background_task_rows_ref().to_vec();
    for info in [&finished, &cleaned, &started] {
        let _ = std::fs::remove_file(manager.status_path_for(&info.task_id));
        let _ = std::fs::remove_file(manager.output_path_for(&info.task_id));
    }

    let row = |task_id: &str| {
        rows.iter()
            .find(|row| row.task_id == task_id)
            .map(|row| row.status)
    };
    assert_eq!(
        row(&finished.task_id),
        Some(crate::tui::BackgroundTaskRowStatus::Completed),
        "{rows:?}"
    );
    assert_eq!(row(&cleaned.task_id), None, "{rows:?}");
    assert_eq!(row(&started.task_id), None, "{rows:?}");
}

#[test]
fn history_speed_capabilities_are_authoritative_and_identity_scoped() {
    let mut app = create_test_app();
    app.is_remote = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let history = |session: &str, model: &str, tiers: Option<Vec<String>>| {
        let mut event = startup_history(session);
        if let ServerEvent::History {
            provider_name,
            provider_model,
            available_service_tiers,
            ..
        } = &mut event
        {
            *provider_name = Some("openai".into());
            *provider_model = Some(model.into());
            *available_service_tiers = tiers;
        }
        event
    };
    handle_server_event(
        &mut app,
        history(
            "speed-session",
            "gpt-6-astra",
            Some(vec!["priority".into()]),
        ),
        &mut remote,
    );
    assert_eq!(
        app.remote_available_service_tiers,
        Some(vec!["priority".into()])
    );
    // Missing capability metadata from an old server does not erase a known
    // capability snapshot for the same identity.
    handle_server_event(
        &mut app,
        history("speed-session", "gpt-6-astra", None),
        &mut remote,
    );
    assert_eq!(
        app.remote_available_service_tiers,
        Some(vec!["priority".into()])
    );
    handle_server_event(
        &mut app,
        history("speed-session", "gpt-6-astra", Some(vec![])),
        &mut remote,
    );
    assert_eq!(app.remote_available_service_tiers, Some(vec![]));
    handle_server_event(
        &mut app,
        history("speed-session", "gpt-6.1-sol", None),
        &mut remote,
    );
    assert_eq!(app.remote_available_service_tiers, None);
    app.remote_available_service_tiers = Some(vec!["priority".into()]);
    let model_changed = serde_json::from_value(serde_json::json!({
        "type": "model_changed", "id": 1, "model": "gpt-6-astra", "provider_name": "openai"
    }))
    .unwrap();
    app.model_catalog_after_history = false;
    handle_server_event(&mut app, model_changed, &mut remote);
    assert_eq!(app.remote_available_service_tiers, None);
    assert!(app.model_catalog_after_history);
    app.model_catalog_after_history = false;
    handle_server_event(
        &mut app,
        ServerEvent::AvailableModelsUpdated {
            provider_name: Some("openai".into()),
            provider_model: Some("gpt-6-astra".into()),
            available_models: vec![],
            available_model_routes: vec![],
        },
        &mut remote,
    );
    assert!(app.model_catalog_after_history);
    app.remote_available_service_tiers = Some(vec!["priority".into()]);
    handle_server_event(
        &mut app,
        history("another-speed-session", "gpt-6-astra", None),
        &mut remote,
    );
    assert_eq!(app.remote_available_service_tiers, None);
}
