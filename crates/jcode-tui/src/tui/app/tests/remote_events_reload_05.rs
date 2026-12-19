// Purpose: Reproduce busy and disconnected sends and restore queued work and quota holds after reload.
// Invariants: Maintain interrupt order, preserve retry budgets and avoid prematurely dispatching held prompts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/completion_gates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/ownership_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/soft_interrupts.rs
// ├── external: std [test]
// └── external: tokio [test]
// Regression tests for issue #391: a queued message must survive a reload or
// disconnect that races the turn-end dispatch, staying queued until the turn
// naturally completes instead of silently disappearing.
//
// The drop happened when a queued follow-up had already been dequeued into an
// in-flight send. That in-flight shape lives only in
// `rate_limit_pending_message` as `is_system && !auto_retry`, which has no
// retry path: the tick resend requires a `rate_limit_reset` timestamp and the
// disconnect resend requires `auto_retry`. Both the disconnect handler and the
// reload snapshot must therefore fold it back into the queue.

#[test]
fn test_reload_soft_interrupt_recovery_preserves_order_across_verdict_groups() {
    use crate::protocol::ServerEvent;
    use crate::tui::backend::soft_interrupt_client_id;

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for duplicate_content in [false, true] {
        let mut app = create_test_app();
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let first = "original request";
        let second = if duplicate_content {
            first
        } else {
            "correction"
        };
        app.track_pending_soft_interrupt(41, first.into());
        app.track_pending_soft_interrupt(42, second.into());
        app.track_pending_soft_interrupt(43, "final correction".into());
        app.queued_messages.push("later queued request".into());

        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        let cancel_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
        app.handle_server_event(
            ServerEvent::SoftInterruptsCancelled {
                id: cancel_id,
                // Deliberately reversed within the group, with the first send
                // in the other group because its receipt was lost on reload.
                cancelled: vec![soft_interrupt_client_id(43), soft_interrupt_client_id(42)],
                not_queued: vec![soft_interrupt_client_id(41)],
            },
            &mut remote,
        );
        assert_eq!(
            app.queued_messages,
            [first, second, "final correction", "later queued request"]
        );
        assert!(app.pending_soft_interrupts.is_empty());
        assert!(app.pending_soft_interrupt_requests.is_empty());
        assert!(app.sent_soft_interrupts.is_empty());
    }
}

#[test]
fn test_busy_automatic_continuation_waits_for_running_turn_without_retrying() {
    for auto_retry in [false, true] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.auto_poke_incomplete_todos = false;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        rt.block_on(remote::begin_remote_send(
            &mut app,
            &mut remote,
            String::new(),
            vec![],
            true,
            Some("Continue the pending task".to_string()),
            auto_retry,
            2,
        ))
        .unwrap();
        let rejected_id = app.current_message_id.unwrap();
        let retry_reminder = app
            .rate_limit_pending_message
            .as_ref()
            .unwrap()
            .system_reminder
            .clone()
            .unwrap();
        assert!(retry_reminder.contains("Retry the interrupted execution"));
        assert!(retry_reminder.ends_with("Continue the pending task"));
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: rejected_id,
                message: "Already processing a message".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );

        assert!(app.is_processing);
        assert!(app.current_message_id.is_none());
        assert!(app.rate_limit_pending_message.is_none());
        assert!(app.rate_limit_reset.is_none());
        assert_eq!(
            app.hidden_queued_system_messages,
            std::slice::from_ref(&retry_reminder)
        );
        assert!(!app.display_messages().iter().any(|m| m.role == "error"));
        assert!(app.pending_fallback_offer.is_none());

        // Real live activity clears the resume snapshot. That must not turn
        // the running turn into a synthetic startup send on the next event.
        app.handle_server_event(
            crate::protocol::ServerEvent::ReasoningDelta {
                text: "Still working".to_string(),
            },
            &mut remote,
        );
        assert!(app.remote_resume_activity.is_none());
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        rt.block_on(remote::handle_tick(&mut app, &mut remote));
        assert!(app.is_processing);
        assert!(app.current_message_id.is_none());
        assert_eq!(
            app.hidden_queued_system_messages,
            std::slice::from_ref(&retry_reminder)
        );

        app.handle_server_event(
            crate::protocol::ServerEvent::MessageEnd { stop_reason: None },
            &mut remote,
        );
        let ops = app.stream_buffer.flush();
        app.apply_stream_ops(ops);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 0 }, &mut remote);
        assert!(
            !app.is_processing,
            "only real turn completion releases the queue"
        );
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        assert!(app.is_processing);
        assert!(app.hidden_queued_system_messages.is_empty());
        assert_eq!(
            app.rate_limit_pending_message
                .as_ref()
                .unwrap()
                .system_reminder
                .as_deref(),
            Some(retry_reminder.as_str())
        );
    }
}

#[test]
fn test_busy_rejection_restores_user_queued_followup() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    app.queued_messages.push("my follow-up".to_string());
    app.queued_message_images
        .push(("image/png".to_string(), "YWJj".to_string()));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let queued_images = app.queued_message_images.clone();

    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut remote,
        "my follow-up".to_string(),
        queued_images,
        false,
        None,
        false,
        0,
    ))
    .unwrap();
    app.queued_messages.clear();
    app.queued_message_images.clear();
    let rejected_id = app.current_message_id.unwrap();

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: rejected_id,
            message: "Already processing a message".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.is_processing);
    assert_eq!(app.queued_messages, ["my follow-up"]);
    assert_eq!(app.queued_message_images.len(), 1);
    assert!(app.rate_limit_pending_message.is_none());
}

#[test]
fn test_external_stream_with_queued_followup_is_not_synthetic_startup() {
    let mut app = create_test_app();
    app.is_remote = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.queued_messages
        .push("Wait until this turn ends".to_string());
    app.handle_server_event(
        crate::protocol::ServerEvent::ReasoningDelta {
            text: "Working on the original task".to_string(),
        },
        &mut remote,
    );
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    assert!(app.is_processing);
    assert!(app.current_message_id.is_none());
    assert_eq!(app.queued_messages(), &["Wait until this turn ends"]);
    assert!(app.rate_limit_pending_message.is_none());
}

#[test]
fn test_disconnect_recovers_inflight_queued_continuation_to_queue() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();

    // A queued follow-up was dequeued and handed to begin_remote_send: it now
    // lives only in rate_limit_pending_message with the queued-continuation
    // shape (is_system, no auto-retry, no scheduled reset).
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(12);
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "queued follow-up in flight".to_string(),
        images: vec![],
        is_system: true,
        system_reminder: Some("hidden reminder".to_string()),
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    app.rate_limit_reset = None;

    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);

    // The in-flight continuation must be back on the queue, not dropped.
    assert_eq!(app.queued_messages(), &["queued follow-up in flight"]);
    assert_eq!(app.hidden_queued_system_messages, vec!["hidden reminder"]);
    assert!(
        app.rate_limit_pending_message.is_none(),
        "recovered continuation must not linger as an unreachable pending message"
    );
}

#[test]
fn test_disconnect_still_clears_pending_for_non_queued_shapes() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();

    // A plain user message pending (not the queued-continuation shape) keeps
    // the old behavior when it cannot schedule a retry: exhausted attempts
    // clear it rather than re-queueing as a system continuation.
    app.is_processing = true;
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "user retry message".to_string(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: true,
        retry_attempts: u8::MAX,
        retry_at: None,
        overload_attempts: 0,
    });

    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);

    assert!(
        app.queued_messages().is_empty(),
        "non-continuation pending shapes must not be converted into queued messages"
    );
}

#[test]
fn test_reload_keeps_overload_resend_budget() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-overload-budget-reload-{}", std::process::id());
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "explain the bug".to_string(),
            images: vec![],
            is_system: false,
            system_reminder: None,
            auto_retry: true,
            retry_attempts: 0,
            retry_at: None,
            overload_attempts: 2,
        });
        app.rate_limit_reset = Some(Instant::now() + Duration::from_secs(60));

        app.save_input_for_reload(&session_id);
        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        let pending = restored
            .rate_limit_pending_message
            .expect("held turn must survive reload");
        assert_eq!(
            pending.overload_attempts, 2,
            "reload must not reset the overload resend budget"
        );
    });
}

#[test]
fn test_save_input_for_reload_persists_inflight_queued_continuation() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-391-inflight-{}", std::process::id());

        // Simulate the reload racing the dispatch: one message still queued, one
        // already dequeued into the in-flight pending slot.
        app.queued_messages.push("still queued".to_string());
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "dispatched but unfinished".to_string(),
            images: vec![],
            is_system: true,
            system_reminder: Some("hidden reminder".to_string()),
            auto_retry: false,
            retry_attempts: 0,
            retry_at: None,
            overload_attempts: 0,
        });
        app.rate_limit_reset = None;

        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert_eq!(
            restored.queued_messages,
            vec!["dispatched but unfinished", "still queued"],
            "the in-flight continuation must be persisted at the front of the queue"
        );
        assert_eq!(
            restored.hidden_queued_system_messages,
            vec!["hidden reminder"]
        );
        assert!(
            restored.rate_limit_pending_message.is_none(),
            "the continuation must not also restore as an unreachable pending message"
        );
    });
}

#[test]
fn test_quota_hold_survives_reload_without_immediate_submission() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let reset = Instant::now() + Duration::from_secs(3600);
        app.rate_limit_reset = Some(reset);
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "held user turn".to_string(),
            images: vec![("image/png".to_string(), "payload".to_string())],
            is_system: false,
            system_reminder: None,
            auto_retry: false,
            retry_attempts: 0,
            retry_at: None,
            overload_attempts: 0,
        });
        app.save_input_for_reload(&app.session.id);
        let restored = App::restore_input_for_reload(&app.session.id).unwrap();
        assert!(
            !restored.submit_on_restore,
            "quota holds must not become startup sends"
        );
        let mut reloaded = create_test_app();
        reloaded.apply_restored_reload_input(restored);
        assert!(reloaded.input.is_empty());
        assert!(reloaded.rate_limit_reset.unwrap() > Instant::now() + Duration::from_secs(3500));
        let pending = reloaded.rate_limit_pending_message.as_ref().unwrap();
        assert_eq!(pending.content, "held user turn");
        assert_eq!(
            pending.images,
            [("image/png".to_string(), "payload".to_string())]
        );
        assert!(!pending.auto_retry);
        assert_eq!(pending.retry_at, reloaded.rate_limit_reset);
    });
}

#[path = "remote_events_reload_05/completion_gates.rs"]
mod completion_gates;

#[path = "remote_events_reload_05/ownership_followups.rs"]
mod ownership_followups;

#[test]
fn test_save_input_for_reload_removes_stale_file_when_state_is_empty() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-391-stale-{}", std::process::id());
        app.queued_messages.push("old queued".to_string());
        app.save_input_for_reload(&session_id);
        let path = crate::storage::jcode_dir()
            .unwrap()
            .join(format!("client-input-{session_id}"));
        assert!(path.exists());
        // Another client may own a fresh snapshot; an empty client cannot delete it.
        app.queued_messages.clear();
        app.save_input_for_reload(&session_id);
        assert!(path.exists());
        let target = std::time::SystemTime::now() - Duration::from_secs(400);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(target)
            .unwrap();
        app.save_input_for_reload(&session_id);
        assert!(
            !path.exists(),
            "a stale queue must not resurrect on restore"
        );
    });
}

// Legacy gate observations must never queue a digest or weak-point notice.
// Normal completion still requests a final response and ends the poke cycle.
include!("remote_reload_followup_tests.rs");
