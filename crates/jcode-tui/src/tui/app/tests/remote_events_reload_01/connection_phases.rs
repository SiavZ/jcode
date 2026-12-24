// Purpose: Check stream finalizing, connection phases and running tool status of a remote turn.
// Invariants: Phase time restarts per attempt, and throughput is measured only while streaming.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/connection_phases.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn test_handle_server_event_message_end_marks_stream_as_finalizing_without_stall_mode() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.streaming.streaming_tps_collect_output = true;

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::MessageEnd { stop_reason: None },
        &mut remote,
    );

    assert!(needs_redraw);
    assert!(app.stream_message_ended);
    assert!(matches!(app.status, ProcessingStatus::Streaming));
    assert!(app.streaming.streaming_tps_collect_output);
}

#[test]
fn test_remote_done_flushes_paced_backlog_immediately() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.current_message_id = Some(42);
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    // A slow runtime startup can bank a full reveal step (48 characters).
    // Keep more than one frame queued regardless of the scheduler.
    let response = "paced text".repeat(10);
    let ops = app.stream_buffer.push_text(&response);
    app.apply_stream_ops(ops);
    assert!(!app.stream_buffer.is_empty());

    app.handle_server_event(
        crate::protocol::ServerEvent::MessageEnd { stop_reason: None },
        &mut remote,
    );
    app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);

    assert!(
        app.stream_buffer.is_empty(),
        "Done should flush remaining backlog immediately"
    );
    assert!(!app.is_processing);
    assert_eq!(app.deferred_stream_done_id, None);
    assert!(
        app.display_messages
            .iter()
            .any(|message| { message.role == "assistant" && message.content == response })
    );
}

#[test]
fn test_handle_server_event_tps_connection_phase_streaming_starts_collection_only_for_streaming() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: "waiting for response".to_string(),
        },
        &mut remote,
    );

    assert!(!app.streaming.streaming_tps_collect_output);
    assert!(app.streaming.streaming_tps_start.is_none());

    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: "streaming".to_string(),
        },
        &mut remote,
    );

    assert!(app.streaming.streaming_tps_collect_output);
    assert!(app.streaming.streaming_tps_start.is_some());
    assert!(matches!(app.status, ProcessingStatus::Streaming));
}

#[test]
fn test_connection_phase_elapsed_resets_per_attempt_not_per_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // Simulate a long-running turn: the whole-turn timer has been ticking for
    // well over the "suspiciously long" yellow threshold.
    app.is_processing = true;
    app.processing_started = Some(Instant::now() - Duration::from_secs(120));
    assert!(crate::tui::TuiState::elapsed(&app).unwrap() > Duration::from_secs(60));

    // A later round-trip enters the connecting phase. The per-attempt timer
    // must start fresh, so it reads as a brief connect (well under 10s) instead
    // of inheriting the 120s whole-turn elapsed and rendering yellow.
    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: "connecting".to_string(),
        },
        &mut remote,
    );

    assert!(matches!(
        app.status,
        ProcessingStatus::Connecting(crate::message::ConnectionPhase::Connecting)
    ));
    let phase_elapsed = crate::tui::TuiState::connection_phase_elapsed(&app)
        .expect("connection phase elapsed should be tracked");
    assert!(
        phase_elapsed < Duration::from_secs(5),
        "per-attempt connection elapsed should be fresh, got {:?}",
        phase_elapsed
    );

    // Sub-phase transitions within the same attempt must not restart the timer.
    let started = app.connection_phase_started;
    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: "waiting for response".to_string(),
        },
        &mut remote,
    );
    assert_eq!(
        app.connection_phase_started, started,
        "sub-phase transitions should keep the same per-attempt start"
    );

    // Streaming clears the per-attempt timer.
    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: "streaming".to_string(),
        },
        &mut remote,
    );
    assert!(app.connection_phase_started.is_none());
}

#[test]
fn test_remote_tool_exec_after_turn_step_detail_shows_running_tool() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    use crate::protocol::ServerEvent as E;
    for event in [
        E::ToolStart {
            id: "t1".into(),
            name: "bg".into(),
        },
        E::ConnectionPhase {
            phase: "streaming".into(),
        },
        E::ToolInput {
            id: Some("t1".into()),
            delta: r#"{"action":"wait","intent":"wait deploy"}"#.into(),
        },
        E::MessageEnd {
            stop_reason: Some("tool_use".into()),
        },
        E::StatusDetail {
            detail: crate::protocol::turn_step_detail("waiting for provider to close stream"),
        },
        E::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            effective_budget: None,
            input: 1,
            output: 2,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
        },
        E::StatusDetail {
            detail: crate::protocol::turn_step_detail("saving response, preparing tools"),
        },
        E::ToolExec {
            id: "t1".into(),
            name: "bg".into(),
        },
    ] {
        app.handle_server_event(event, &mut remote);
    }
    assert!(
        matches!(app.status, ProcessingStatus::RunningTool(_)),
        "{:?}",
        app.status
    );
}
