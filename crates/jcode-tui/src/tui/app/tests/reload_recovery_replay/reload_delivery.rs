// Purpose: Check failed sends, delayed history and duplicate recovery directives around dispatch.
// Invariants: Preserve newer drafts and elapsed time. Deduplicate deliveries within the same session and reload.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn reload_recovery_prepared_send_failure_restores_draft_without_exiting() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    connection.mark_history_loaded();
    connection.close_dummy_peer();
    let images = vec![("image/png".to_string(), "preserved-image".to_string())];
    let result = rt.block_on(remote::submit_prepared_remote_input(
        &mut app,
        &mut connection,
        input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: "Continue the interrupted work".to_string(),
            expanded: "Expanded instructions for the interrupted work".to_string(),
            images: images.clone(),
        },
    ));
    assert!(
        result.is_ok(),
        "recoverable transport failures must not escape the TUI loop"
    );
    assert!(!app.is_processing);
    assert!(app.current_message_id.is_none());
    assert_eq!(app.input, "Continue the interrupted work [image 1]");
    assert_eq!(app.cursor_pos, app.input.len());
    assert_eq!(app.pending_images, images);
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.role == "user")
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|message| message.content.contains("Failed to send message:"))
    );
    assert_eq!(
        app.last_submitted_input.as_deref(),
        Some("Continue the interrupted work")
    );
}

#[test]
fn reload_recovery_keyboard_send_failure_keeps_client_and_draft_alive() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.input = "Keep this prompt".to_string();
    app.cursor_pos = app.input.len();
    let images = vec![("image/png".to_string(), "preserved-image".to_string())];
    app.pending_images = images.clone();
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    connection.mark_history_loaded();
    connection.close_dummy_peer();
    let result =
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut connection));
    assert!(result.is_ok());
    assert_eq!(app.input, "Keep this prompt [image 1]");
    assert_eq!(app.pending_images, images);
    assert!(!app.is_processing);
    assert!(
        app.display_messages()
            .iter()
            .any(|message| message.content.contains("Failed to send message:"))
    );
}

#[test]
fn reload_recovery_deferred_send_failure_preserves_newer_draft() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for after_model_switch in [false, true] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.auto_poke_incomplete_todos = false;
        let mut connection = crate::tui::backend::RemoteConnection::dummy();
        app.remote_model_switch_in_flight = after_model_switch;
        let held_image = ("image/png".to_string(), "held-image".to_string());
        app.input = "Held prompt".into();
        app.pending_images = vec![held_image.clone()];
        app.ensure_input_image_markers();
        let mut prepared = input::take_prepared_input(&mut app);
        prepared.expanded = "Expanded held prompt".into();
        rt.block_on(remote::submit_prepared_remote_input(
            &mut app,
            &mut connection,
            prepared,
        ))
        .unwrap();
        let new_image = ("image/png".to_string(), "new-image".to_string());
        app.input = "Newer unsent draft".to_string();
        app.pending_images = vec![new_image.clone()];
        app.ensure_input_image_markers();
        app.cursor_pos = app.input.len();
        connection.mark_history_loaded();
        app.remote_model_switch_in_flight = false;
        connection.close_dummy_peer();
        rt.block_on(remote::process_remote_followups(&mut app, &mut connection));
        assert_eq!(app.input, "Newer unsent draft [image 1]");
        assert_eq!(app.pending_images, vec![new_image]);
        assert!(!app.is_processing);
        assert!(app.pending_prompt_after_model_switch.is_none());
        assert!(app.pending_prompt_before_history.is_none());
        assert!(
            app.display_messages()
                .iter()
                .any(|message| message.content.contains("Previous prompt saved"))
        );
        app.undo_input_change();
        assert_eq!(app.input, "Held prompt [image 1]");
        assert_eq!(app.pending_images, vec![held_image]);
        assert_eq!(app.input_without_owned_image_markers(), "Held prompt");
        assert!(
            app.display_messages()
                .iter()
                .any(|message| message.content.contains("Failed to send message:"))
        );
    }
}

#[test]
fn reload_recovery_preserves_visible_turn_timer_through_dispatch() {
    let _env_guard = crate::storage::lock_test_env();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for has_visible_timer in [true, false] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.auto_poke_incomplete_todos = false;
        app.is_processing = true;
        let started = Instant::now() - Duration::from_secs(90);
        app.processing_started = Some(started);
        app.visible_turn_started = has_visible_timer.then_some(started);
        let session_id = crate::id::new_id("reload_timer");
        app.remote_session_id = Some(session_id.clone());
        let ctx = reload_replay_context(&session_id);
        ctx.save().unwrap();
        remote::finalize_reload_reconnect(
            &mut app,
            Some(&session_id),
            remote::ReloadReconnectHints {
                reload_ctx_for_session: Some(ctx),
                has_client_reload_marker: true,
            },
            true,
        );
        assert!(!app.is_processing);
        assert!(app.processing_started.is_none());
        assert_eq!(app.visible_turn_started, Some(started));
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        assert!(app.is_processing);
        assert!(app.current_message_id.is_some());
        assert_eq!(app.visible_turn_started, Some(started));
        assert!(app.elapsed().unwrap() >= Duration::from_secs(90));
    }
}

#[test]
fn reload_recovery_delayed_history_after_dispatch_does_not_send_again() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    let session_id = crate::id::new_id("reload_delayed_history");
    app.remote_session_id = Some(session_id.clone());
    let ctx = reload_replay_context(&session_id);
    ctx.save().unwrap();
    remote::finalize_reload_reconnect(
        &mut app,
        Some(&session_id),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: Some(ctx.clone()),
            has_client_reload_marker: true,
        },
        false,
    );
    assert_eq!(app.hidden_queued_system_messages.len(), 1);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(app.current_message_id.is_some());
    let after_first_send = remote.next_request_id_for_test();

    // The server assembled this snapshot before accepting the first request.
    // It arrives after the local queue and retry slot have both been consumed.
    let directive = ReloadContext::recovery_directive(Some(&ctx), true, "", None).unwrap();
    app.handle_server_event(reload_replay_history(&session_id, directive), &mut remote);
    assert!(app.hidden_queued_system_messages.is_empty());
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    assert_eq!(remote.next_request_id_for_test(), after_first_send);
}

#[test]
fn reload_recovery_delayed_history_after_completion_does_not_restart_turn() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let session_id = "reload_finished_history";
    let directive =
        ReloadContext::recovery_directive(Some(&reload_replay_context(session_id)), true, "", None)
            .unwrap();
    let history = reload_replay_history(session_id, directive);
    app.handle_server_event(history.clone(), &mut remote);
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    let after_first_send = remote.next_request_id_for_test();
    assert!(app.hidden_queued_system_messages.is_empty());
    let id = app.current_message_id.unwrap();
    app.handle_server_event(
        crate::protocol::ServerEvent::TextDelta {
            text: "Task complete.".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::MessageEnd { stop_reason: None },
        &mut remote,
    );
    app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote);
    app.handle_server_event(history, &mut remote);
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    assert!(app.hidden_queued_system_messages.is_empty());
    assert_eq!(remote.next_request_id_for_test(), after_first_send);
}

#[test]
fn reload_recovery_history_then_local_context_preserves_active_turn() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = create_test_app();
    let session_id = crate::id::new_id("reload_history_first");
    let ctx = reload_replay_context(&session_id);
    ctx.save().unwrap();
    let directive =
        ReloadContext::recovery_directive(Some(&ctx), true, "different background note", None)
            .unwrap();
    assert!(remote::queue_reload_continuation_once(
        &mut app,
        &session_id,
        directive,
        "continue"
    ));
    app.hidden_queued_system_messages.clear();
    app.is_processing = true;
    // A resumed turn can be active without a locally assigned message id.
    app.current_message_id = None;
    remote::finalize_reload_reconnect(
        &mut app,
        Some(&session_id),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: Some(ctx),
            has_client_reload_marker: true,
        },
        false,
    );
    assert!(app.is_processing);
    assert!(app.hidden_queued_system_messages.is_empty());
}

#[test]
fn reload_recovery_dedup_is_session_scoped_and_resets_for_new_reload() {
    let mut app = create_test_app();
    let directive = ReloadContext::recovery_directive(
        Some(&reload_replay_context("session-a")),
        true,
        "",
        None,
    )
    .unwrap();
    assert!(remote::queue_reload_continuation_once(
        &mut app,
        "session-a",
        directive.clone(),
        "continue"
    ));
    app.hidden_queued_system_messages.clear();
    assert!(!remote::queue_reload_continuation_once(
        &mut app,
        "session-a",
        directive.clone(),
        "continue"
    ));
    assert!(remote::queue_reload_continuation_once(
        &mut app,
        "session-b",
        directive.clone(),
        "continue"
    ));
    app.hidden_queued_system_messages.clear();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.handle_server_event(
        crate::protocol::ServerEvent::Reloading { new_socket: None },
        &mut remote,
    );
    assert!(remote::queue_reload_continuation_once(
        &mut app,
        "session-a",
        directive,
        "continue"
    ));
}

/// F-B6-1: two daemon stops cut two turns while the terminal stays open.
#[test]
fn each_interrupted_turn_is_continued_once() {
    let mut app = create_test_app();
    let mut queue = |cut: &str| {
        let text = ReloadContext::interrupted_session_continuation_message();
        let directive = crate::tool::selfdev::ReloadRecoveryDirective {
            continuation_message: format!("{text} (Interrupted turn {cut})"),
            ..Default::default()
        };
        remote::queue_reload_continuation_once(&mut app, "session-a", directive, "continue")
    };
    assert!(queue("a1.a1"));
    assert!(!queue("a1.a1"));
    assert!(queue("b2.b2"), "the second cut turn is never continued");
}

/// Only the watchdog's stop is followed by the same turn again.
#[test]
fn only_the_stall_guard_announces_a_retry() {
    use tokio::io::AsyncBufReadExt;
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        for (reason, retry) in [("stall_guard", true), ("remote.cancel", false)] {
            let mut connection = crate::tui::backend::RemoteConnection::dummy();
            let mut peer = tokio::io::BufReader::new(connection.take_dummy_peer().unwrap());
            connection.cancel_with_reason(reason).await.unwrap();
            let mut line = String::new();
            peer.read_line(&mut line).await.unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["type"], "cancel");
            assert_eq!(request["retry"] == true, retry, "{reason}");
        }
    });
}

/// Another client's message took the place of the terminal's hidden
/// continuation. Nothing may continue the old turn after that.
#[test]
fn superseded_continuation_is_not_retried() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    app.last_submitted_input = Some("the prompt of the cut turn".into());
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    connection.mark_history_loaded();
    app.hidden_queued_system_messages
        .push(ReloadContext::interrupted_session_continuation_message());
    rt.block_on(remote::handle_tick(&mut app, &mut connection));
    let id = app.current_message_id.expect("the tick sends the continuation");
    let shown = app.display_messages().len();
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id,
            message: crate::server::SUPERSEDED_CONTINUATION.into(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut connection,
    );
    let new: Vec<_> = app.display_messages()[shown..]
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(new, [crate::server::SUPERSEDED_CONTINUATION]);
    assert!(app.rate_limit_reset.is_none() && app.rate_limit_pending_message.is_none());
    assert!(app.last_submitted_input.is_none() && app.input.is_empty());
    rt.block_on(remote::handle_tick(&mut app, &mut connection));
    assert!(!app.is_processing, "sent the superseded continuation again");
}
