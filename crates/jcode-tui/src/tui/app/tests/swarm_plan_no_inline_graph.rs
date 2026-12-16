// Purpose: Apply a remote plan event and inspect both plan state and chat.
// Invariants: The client retains plan identity, version and items without inserting a transcript diagram.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_no_inline_graph.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
#[test]
fn swarm_plan_updates_state_without_adding_an_inline_diagram() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let message_count = app.display_messages().len();

    let item = crate::plan::PlanItem {
        content: "write a haiku".to_string(),
        status: "running".to_string(),
        priority: "high".to_string(),
        id: "haiku-1".to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: Some("worker-fox".to_string()),
    };

    app.handle_server_event(
        crate::protocol::ServerEvent::SwarmPlan {
            swarm_id: "test-swarm".to_string(),
            version: 3,
            items: vec![item.clone()],
            participants: vec!["session_a".to_string()],
            reason: None,
            summary: None,
        },
        &mut remote,
    );

    assert_eq!(app.swarm_plan_swarm_id.as_deref(), Some("test-swarm"));
    assert_eq!(app.swarm_plan_version, Some(3));
    assert_eq!(app.swarm_plan_items, vec![item]);
    assert_eq!(
        app.display_messages().len(),
        message_count,
        "plan updates should not add transcript messages"
    );
    assert!(app.display_messages().iter().all(|message| {
        !message
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("Plan graph · "))
    }));
}

#[path = "swarm_plan_graph_inline/streaming_commit.rs"]
mod streaming_commit;

#[path = "swarm_plan_reset_tests.rs"]
mod swarm_plan_reset_tests;
