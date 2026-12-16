// Purpose: Check swarm plan retention on history refresh and cleanup on session switch or clear.
// Invariants: Only same-session history retains the plan. Both clear commands also release the pinned diagram.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::rewind_recovery::empty_history;
use super::*;
use crate::tui::backend::RemoteConnection;
use crate::tui::mermaid;

fn seed_swarm_plan(app: &mut App, remote: &mut RemoteConnection) {
    remote.mark_history_loaded();
    app.handle_server_event(
        crate::protocol::ServerEvent::SwarmPlan {
            swarm_id: "test-swarm".into(),
            version: 3,
            items: vec![crate::plan::PlanItem {
                id: "haiku-1".into(),
                content: "write a haiku".into(),
                status: "running".into(),
                priority: "high".into(),
                subsystem: None,
                file_scope: vec![],
                blocked_by: vec![],
                assigned_to: None,
            }],
            participants: vec![],
            reason: None,
            summary: None,
        },
        remote,
    );
    assert_eq!(app.swarm_plan_items.len(), 1);
    assert_eq!(app.swarm_plan_version, Some(3));
    assert_eq!(app.swarm_plan_swarm_id.as_deref(), Some("test-swarm"));
}

fn assert_plan_cleared(app: &App) {
    assert!(app.swarm_plan_items.is_empty());
    assert_eq!(app.swarm_plan_version, None);
    assert_eq!(app.swarm_plan_swarm_id, None);
}

#[test]
fn test_history_keeps_swarm_plan_only_for_the_same_session() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    app.is_remote = true;
    app.remote_session_id = Some("session_same".into());
    seed_swarm_plan(&mut app, &mut remote);
    let items = app.swarm_plan_items.clone();

    // Same-session history refresh keeps the plan snapshot.
    app.handle_server_event(empty_history(1, "session_same"), &mut remote);
    assert_eq!(remote.session_id(), Some("session_same"));
    assert_eq!(app.swarm_plan_items, items);
    assert_eq!(app.swarm_plan_version, Some(3));
    assert_eq!(app.swarm_plan_swarm_id.as_deref(), Some("test-swarm"));

    // Session-changing history clears the snapshot without restoring a diagram.
    app.handle_server_event(empty_history(2, "session_other"), &mut remote);
    assert_eq!(app.remote_session_id.as_deref(), Some("session_other"));
    assert_plan_cleared(&app);
    assert!(app.display_messages().iter().all(|message| {
        !message
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("Plan graph · "))
    }));
}

fn seed_pinned_diagram(app: &mut App) {
    // Plans no longer render inline. Seed an independent transcript diagram.
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    mermaid::clear_active_diagrams();
    mermaid::register_active_diagram(0x444, 320, 240, None);
    app.sync_diagram_fit_context();
    assert_eq!(app.last_visible_diagram_hash, Some(0x444));
}

fn assert_full_discard(app: &mut App) {
    assert_plan_cleared(app);
    assert!(mermaid::get_active_diagrams().is_empty());
    app.sync_diagram_fit_context();
    assert_eq!(app.last_visible_diagram_hash, None);
}

/// Path 1: local `/clear` (commands.rs -> reset_current_session at
/// commands_review.rs). A full transcript discard: it now also clears the
/// process-global ACTIVE_DIAGRAMS registry, so neither the pinned pane nor
/// the Margin info widget can keep showing a diagram from the old
/// transcript, including its swarm plan snapshot.
#[test]
fn test_local_clear_command_clears_active_diagrams_and_swarm_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    seed_swarm_plan(&mut app, &mut remote);
    seed_pinned_diagram(&mut app);

    assert!(commands::handle_session_command(&mut app, "/clear"));

    assert_full_discard(&mut app);
}

/// Path 4: remote `/clear` (remote/key_handling.rs). A full transcript
/// discard like path 1: the server session is cleared, so the registry is
/// re-scoped too, along with the old session's swarm plan snapshot.
#[test]
fn test_remote_clear_command_clears_active_diagrams_and_swarm_plan_state() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.is_remote = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    seed_swarm_plan(&mut app, &mut remote);
    seed_pinned_diagram(&mut app);

    app.input = "/clear".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("remote /clear should succeed");
    assert_eq!(
        crate::tui::TuiState::status_notice(&app).as_deref(),
        Some("Session cleared"),
        "remote /clear path executed"
    );

    assert_full_discard(&mut app);
}
