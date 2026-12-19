// Purpose: Contrast local clear, rewind, recovery and disconnected screen clearing in the old diagram suite.
// Invariants: Distinguish full discards from restorable history and spacer-only changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

/// Margin-mode counterpart of path 1, the exact user-visible bug the fix
/// targets: immediately after a local `/clear`, the Margin info widget
/// (which draws `get_active_diagrams()[0]`, info_widget.rs) must no longer
/// list a diagram from the discarded transcript.
#[test]
fn test_local_clear_command_empties_margin_info_widget_diagram_list() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::margin();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Margin;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);
    assert_eq!(
        crate::tui::TuiState::info_widget_data(&app)
            .diagrams
            .first()
            .map(|d| d.hash),
        Some(stale_hash),
        "seed: the margin widget lists the rendered plan graph"
    );

    assert!(super::super::commands::handle_session_command(
        &mut app, "/clear"
    ));

    assert!(
        crate::tui::TuiState::info_widget_data(&app)
            .diagrams
            .is_empty(),
        "FIX: after local /clear the Margin info widget lists no diagram \
         from the discarded transcript"
    );

    crate::tui::mermaid::clear_active_diagrams();
}

/// Path 2: local `/rewind N` (commands.rs ~2004) and `/rewind undo`
/// (commands.rs ~1933). Both rebuild the transcript via
/// `clear_display_messages` + re-render; neither unregisters the plan-graph
/// diagram nor resets the swarm plan snapshot. This survival is DELIBERATE
/// (see the comments at the /rewind handlers): retained/restored messages
/// are served from body-cache prefix reuse without re-rendering, so their
/// diagrams would never re-register if the registry were cleared.
#[test]
fn test_local_rewind_and_undo_leave_stale_active_diagram_and_swarm_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    // `/rewind N` needs rewindable stored messages.
    app.session.replace_messages(Vec::new());
    for idx in 1..=2 {
        let text = format!("msg-{idx}");
        app.add_provider_message(Message::user(&text));
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
        );
    }

    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);

    // Truncating rewind (commands.rs ~2004).
    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/rewind 1"
    ));
    assert_transcript_clear_leaks_diagram_and_plan_state(&mut app, stale_hash, "local /rewind N");

    // Rewind undo (commands.rs ~1933) restores the transcript from the
    // snapshot; the plan-graph display message was never stored, so it does
    // not come back, but the diagram and plan state stay stale.
    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/rewind undo"
    ));
    assert_transcript_clear_leaks_diagram_and_plan_state(
        &mut app,
        stale_hash,
        "local /rewind undo",
    );

    crate::tui::mermaid::clear_active_diagrams();
}

/// Path 3: local session recovery (`recover_session_without_tools`,
/// conversation_state.rs ~809). It rebuilds the session into a fresh one but
/// KEEPS every text block, so the registry deliberately survives (the
/// retained messages' diagrams stay backed); the plan state stays stale the
/// same way.
#[test]
fn test_recover_session_without_tools_leaves_stale_active_diagram_and_swarm_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);

    app.recover_session_without_tools();

    assert_transcript_clear_leaks_diagram_and_plan_state(
        &mut app,
        stale_hash,
        "local Ctrl+R recovery (recover_session_without_tools)",
    );

    crate::tui::mermaid::clear_active_diagrams();
}

/// Path 5: Ctrl+L (all connection states) is a terminal-style clear: it
/// appends a blank spacer and snaps to the bottom. The transcript, queue,
/// diagram registry, and swarm plan snapshot are all untouched. `/cls` is
/// the view-only clear.
#[test]
fn test_disconnected_ctrl_l_only_adds_spacer_and_touches_nothing() {
    let _render_lock = scroll_render_test_lock();
    let _mode_guard = DiagramModeOverrideGuard::pinned();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let _stale_hash = seed_rendered_plan_graph(&mut app, &mut remote);
    app.queued_messages.push("queued".to_string());
    let messages_before = app.display_messages().len();
    app.scroll_offset = 10;
    app.auto_scroll_paused = true;

    super::super::remote::handle_disconnected_key(
        &mut app,
        KeyCode::Char('l'),
        KeyModifiers::CONTROL,
    )
    .expect("disconnected Ctrl+L should succeed");

    assert_eq!(app.scroll_offset, 0, "Ctrl+L snaps to the bottom");
    assert!(!app.auto_scroll_paused, "Ctrl+L resumes tail-follow");
    assert!(
        app.display_messages().len() >= messages_before,
        "transcript content is untouched (a spacer may be appended)"
    );
    assert_eq!(app.queued_messages.len(), 1, "queue is untouched");
    assert!(
        !crate::tui::mermaid::get_active_diagrams().is_empty(),
        "diagram registry is untouched"
    );

    crate::tui::mermaid::clear_active_diagrams();
}
