// Purpose: Record retained diagram and plan state after compaction, remote rewind and local session selection.
// Invariants: Keep same-session history distinct from an actual session switch in the dormant suite.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

// ---------------------------------------------------------------------------
// wiring-audit.compaction-rewind-clear-verify: transcript-REPLACEMENT paths
// that bypass `clear_display_messages` entirely.
//
//   A. `apply_compacted_history_window` (state_ui_messages.rs:404) assigns
//      `self.display_messages = messages` wholesale. The window is built from
//      server-side session storage, which never contains the client-only
//      "Plan graph · vN" message, so the coalesced diagram message is DROPPED
//      from the transcript while ACTIVE_DIAGRAMS and the swarm_plan_* snapshot
//      leak (the function touches neither).
//   B. Server-driven remote `/rewind N` / `/rewind undo`: `remote.rewind()`
//      (backend.rs:608) flips `has_loaded_history=false` and the server
//      responds with a fresh History payload for the SAME session id, so
//      `session_changed` (server_events.rs:1585) is FALSE and the plan-state
//      clearing block (server_events.rs:1637-1639) never runs. The transcript
//      is replaced via `replace_display_messages` (dropping the plan graph),
//      while ACTIVE_DIAGRAMS and swarm_plan_* leak.
//   C. Local (non-remote) session picker `/resume` current-terminal switch:
//      `handle_session_picker_current_terminal_selection`
//      (inline_interactive.rs:2128) only queues the target on
//      `workspace_client.queue_resume_session`; the queued resume is consumed
//      exclusively by remote::handle_tick (app/remote.rs:136). local::handle_tick
//      (app/local.rs:63-118) never takes it, so in local mode the switch is a
//      silent no-op: no transcript clear ever happens and the plan graph,
//      plan snapshot, and registered diagram all persist trivially.
// ---------------------------------------------------------------------------

/// Path A: a CompactedHistory window replaces the transcript wholesale
/// (`apply_compacted_history_window` bypasses `clear_display_messages`). The
/// server-built window cannot contain the client-only plan-graph message, so
/// the coalesced "Plan graph · vN" message is dropped, while the process-global
/// ACTIVE_DIAGRAMS entry and the swarm plan snapshot fields survive untouched.
#[test]
fn test_compacted_history_window_drops_plan_graph_but_leaks_diagram_and_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    // CompactedHistory is dropped for inactive sessions, so the app must be
    // attached to the same session the event names (server_events.rs ~1968).
    app.remote_session_id = Some("session_same".to_string());
    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);

    app.handle_server_event(
        crate::protocol::ServerEvent::CompactedHistory {
            id: 42,
            session_id: "session_same".to_string(),
            messages: vec![
                user_history_message("older prompt 1"),
                user_history_message("older prompt 2"),
            ],
            images: vec![],
            compacted_total: 2,
            compacted_visible: 2,
            compacted_remaining: 0,
            compacted_hidden_prompts: 0,
        },
        &mut remote,
    );

    // The window landed: transcript is exactly the server-built message list.
    assert_eq!(
        app.display_messages().len(),
        2,
        "compacted window replaces the transcript wholesale"
    );
    assert_eq!(
        crate::tui::TuiState::status_notice(&app).as_deref(),
        Some("Loaded all 2 compacted messages"),
        "apply_compacted_history_window ran"
    );
    // The coalesced plan-graph message did NOT survive the replacement: the
    // window comes from server session storage, which never holds the
    // client-side "Plan graph · vN" display message.
    assert_transcript_clear_leaks_diagram_and_plan_state(
        &mut app,
        stale_hash,
        "CompactedHistory window (apply_compacted_history_window)",
    );

    crate::tui::mermaid::clear_active_diagrams();
}

/// Path B: server-driven remote `/rewind N` and `/rewind undo`. Both flip
/// `has_loaded_history=false` (backend.rs:608/622) and the server answers
/// with a History payload for the SAME session, so `session_changed` is false
/// and the swarm-plan clearing block (server_events.rs:1637-1639) is skipped.
/// The truncated payload replaces the transcript (dropping the plan graph),
/// while ACTIVE_DIAGRAMS and swarm_plan_* leak.
#[test]
fn test_remote_rewind_history_response_is_not_session_changed_and_leaks_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    app.is_remote = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    remote.set_session_id("session_same".to_string());
    app.remote_session_id = Some("session_same".to_string());

    // `/rewind N` requires at least one rewindable (user/assistant) display
    // message.
    app.push_display_message(DisplayMessage::user("hello"));
    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);

    // --- /rewind 1 ---------------------------------------------------------
    app.input = "/rewind 1".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("remote /rewind should succeed");
    assert!(
        !remote.has_loaded_history(),
        "remote.rewind() must re-open the history gate so the server's \
         truncated History payload can replace the display state"
    );

    // The server responds with a History payload for the SAME session id
    // carrying the truncated message list.
    app.handle_server_event(
        history_event_for_session_with_messages(
            "session_same",
            vec![user_history_message("hello")],
        ),
        &mut remote,
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.starts_with("✓ Rewound to message 1")),
        "rewind notice confirms the rewind History path executed"
    );
    // session_changed was false, so the plan-clearing block was skipped.
    assert_transcript_clear_leaks_diagram_and_plan_state(
        &mut app,
        stale_hash,
        "remote /rewind N (same-session History response)",
    );

    // --- /rewind undo ------------------------------------------------------
    app.input = "/rewind undo".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("remote /rewind undo should succeed");
    assert!(
        !remote.has_loaded_history(),
        "remote.rewind_undo() also re-opens the history gate"
    );
    app.handle_server_event(
        history_event_for_session_with_messages(
            "session_same",
            vec![
                user_history_message("hello"),
                user_history_message("restored"),
            ],
        ),
        &mut remote,
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.starts_with("✓ Undid rewind")),
        "undo notice confirms the rewind-undo History path executed"
    );
    assert_transcript_clear_leaks_diagram_and_plan_state(
        &mut app,
        stale_hash,
        "remote /rewind undo (same-session History response)",
    );

    crate::tui::mermaid::clear_active_diagrams();
}

/// Path C: local (non-remote) session picker current-terminal switch. Enter on
/// a session queues the target via `workspace_client.queue_resume_session`
/// (inline_interactive.rs:2128), but only remote::handle_tick (app/remote.rs:136)
/// ever consumes that queue; local::handle_tick (app/local.rs:63-118) does not.
/// So in local mode the "switch" never happens: no transcript clear, no
/// History event, and the plan graph message, swarm plan snapshot, and
/// registered diagram all persist. The stale state here is not a clear-path
/// leak but the queued switch silently never executing.
#[test]
fn test_local_session_picker_switch_is_never_consumed_and_keeps_plan_graph_state() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    assert!(!app.is_remote, "this pins the local (non-remote) mode path");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);

    // Open a picker with one target and select it in the current terminal.
    app.session_picker_mode = SessionPickerMode::Resume;
    app.session_picker_overlay = Some(RefCell::new(
        crate::tui::session_picker::SessionPicker::new(vec![
            crate::tui::session_picker::SessionInfo {
                id: "session_target_456".to_string(),
                parent_id: None,
                short_name: "target".to_string(),
                icon: "t".to_string(),
                title: "Target".to_string(),
                message_count: 1,
                user_message_count: 1,
                assistant_message_count: 0,
                created_at: chrono::Utc::now(),
                last_message_time: chrono::Utc::now(),
                last_active_at: None,
                working_dir: None,
                model: None,
                provider_key: None,
                is_canary: false,
                is_debug: false,
                saved: false,
                save_label: None,
                status: crate::session::SessionStatus::Closed,
                needs_catchup: false,
                estimated_tokens: 0,
                first_user_prompt: None,
                messages_preview: Vec::new(),
                search_index: "target".to_string(),
                server_name: None,
                server_icon: None,
                source: crate::tui::session_picker::SessionSource::Jcode,
                resume_target: crate::tui::session_picker::ResumeTarget::JcodeSession {
                    session_id: "session_target_456".to_string(),
                },
                external_path: None,
                user_intention: None,
                todo_statuses: Vec::new(),
            },
        ]),
    ));
    app.handle_session_picker_key(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::empty(),
    )
    .expect("session picker enter should succeed");
    assert!(
        app.session_picker_overlay.is_none(),
        "picker closes and reports 'Switching → …'"
    );

    // The local tick loop never consumes the queued resume (only
    // remote::handle_tick at app/remote.rs:136 does), so nothing switches.
    let _ = crate::tui::app::local::handle_tick(&mut app);
    let _ = crate::tui::app::local::handle_tick(&mut app);
    assert_eq!(
        app.workspace_client
            .take_pending_resume_session()
            .as_deref(),
        Some("session_target_456"),
        "CONFIRMED: local ticks leave the queued switch unconsumed \
         (session switching is remote-only)"
    );

    // Because no switch (and therefore no transcript clear or History event)
    // ever happens locally, the plan graph message, plan snapshot, and
    // registered diagram all remain in place.
    assert_eq!(
        plan_graph_titles(&app),
        vec!["Plan graph · v1".to_string()],
        "no transcript clear happened, the plan graph message persists"
    );
    assert!(!app.swarm_plan_items.is_empty());
    assert_eq!(app.swarm_plan_version, Some(1));
    let diagrams = crate::tui::mermaid::get_active_diagrams();
    assert_eq!(diagrams.len(), 1);
    assert_eq!(diagrams[0].hash, stale_hash);

    crate::tui::mermaid::clear_active_diagrams();
}
