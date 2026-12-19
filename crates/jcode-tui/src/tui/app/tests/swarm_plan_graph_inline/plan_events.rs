// Purpose: Capture historic inline plan insertion, ordering, notification scope and Mermaid opt-out behavior.
// Invariants: Distinguish a stale version from a recreated plan and retain state when diagram rendering is disabled.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_events.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_swarm_plan_event_pushes_inline_plan_graph_message() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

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

    let graph_msg = app
        .display_messages()
        .iter()
        .find(|m| m.role == "swarm" && m.title.as_deref() == Some("Plan graph · v3"))
        .expect("SwarmPlan event should push an inline plan graph chat message");
    assert!(
        graph_msg.content.starts_with("```mermaid\nflowchart TD"),
        "plan graph message should carry a mermaid fence: {}",
        &graph_msg.content[..graph_msg.content.len().min(80)]
    );
    assert!(
        graph_msg.content.contains("t_haiku_1") && graph_msg.content.contains("write a haiku"),
        "graph should include the task node: {}",
        graph_msg.content
    );

    // A follow-up plan version updates the trailing graph message in place
    // instead of stacking a second diagram.
    let count_before = app.display_messages().len();
    let mut updated = item;
    updated.status = "completed".to_string();
    app.handle_server_event(
        crate::protocol::ServerEvent::SwarmPlan {
            swarm_id: "test-swarm".to_string(),
            version: 4,
            items: vec![updated],
            participants: vec!["session_a".to_string()],
            reason: None,
            summary: None,
        },
        &mut remote,
    );
    assert_eq!(
        app.display_messages().len(),
        count_before,
        "rapid plan updates must coalesce into the trailing plan graph message"
    );
    let graph_count = app
        .display_messages()
        .iter()
        .filter(|m| {
            m.role == "swarm"
                && m.title
                    .as_deref()
                    .is_some_and(|t| t.starts_with("Plan graph · "))
        })
        .count();
    assert_eq!(
        graph_count, 1,
        "only one trailing plan graph message expected"
    );
    let latest = app
        .display_messages()
        .iter()
        .find(|m| m.title.as_deref() == Some("Plan graph · v4"))
        .expect("trailing graph message should carry the new version");
    assert!(
        latest.content.contains(":::done"),
        "updated status should recolor the node"
    );
}

#[test]
fn test_plan_scope_notification_stays_off_the_transcript() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let count_before = app.display_messages().len();
    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "session_dove_123".to_string(),
            from_name: Some("dove".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("plan".to_string()),
                channel: None,
                tldr: None,
            },
            message: "Plan updated: task 'fix-debug-tests' assigned to session_blowfish_9."
                .to_string(),
        },
        &mut remote,
    );

    assert_eq!(
        app.display_messages().len(),
        count_before,
        "plan-scope churn must not add chat messages"
    );

    // Non-plan swarm notifications still land in the transcript.
    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "session_dove_123".to_string(),
            from_name: Some("dove".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("dm".to_string()),
                channel: None,
                tldr: None,
            },
            message: "DM from dove: hello".to_string(),
        },
        &mut remote,
    );
    assert_eq!(
        app.display_messages().len(),
        count_before + 1,
        "dm notifications keep their chat card"
    );
}

#[test]
fn test_non_plan_swarm_message_between_plan_versions_moves_plan_graph_to_bottom() {
    // A non-plan-scope swarm chat card (e.g. a DM) landing between two
    // SwarmPlan events must NOT stack a second diagram: the single plan-graph
    // message is moved to the bottom of the transcript instead.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    app.handle_server_event(
        swarm_plan_event(3, vec![swarm_plan_graph_item("haiku-1", "write a haiku")]),
        &mut remote,
    );
    assert_eq!(plan_graph_titles(&app), vec!["Plan graph · v3".to_string()]);

    // A DM notification lands as a normal swarm chat card between the two
    // plan versions.
    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "session_dove_123".to_string(),
            from_name: Some("dove".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("dm".to_string()),
                channel: None,
                tldr: None,
            },
            message: "DM from dove: hello".to_string(),
        },
        &mut remote,
    );

    let mut updated = swarm_plan_graph_item("haiku-1", "write a haiku");
    updated.status = "completed".to_string();
    app.handle_server_event(swarm_plan_event(4, vec![updated]), &mut remote);

    let titles = plan_graph_titles(&app);
    assert_eq!(
        titles,
        vec!["Plan graph · v4".to_string()],
        "a swarm DM between plan versions must not stack a second diagram: {titles:?}"
    );
    // The single diagram moved BELOW the DM card (bottom of the transcript).
    let last = app
        .display_messages()
        .last()
        .expect("transcript should not be empty");
    assert_eq!(
        last.title.as_deref(),
        Some("Plan graph · v4"),
        "the plan graph must follow the transcript bottom"
    );
}

#[test]
fn test_out_of_order_older_swarm_plan_version_is_dropped() {
    // A stale (older-version) SwarmPlan broadcast racing behind a newer one
    // must be ignored: neither the diagram nor the snapshot state regresses.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let mut newer_item = swarm_plan_graph_item("haiku-1", "write a haiku");
    newer_item.status = "completed".to_string();
    app.handle_server_event(swarm_plan_event(5, vec![newer_item]), &mut remote);
    assert_eq!(plan_graph_titles(&app), vec!["Plan graph · v5".to_string()]);

    // A stale (older-version) broadcast arrives afterwards.
    app.handle_server_event(
        swarm_plan_event(4, vec![swarm_plan_graph_item("haiku-1", "write a haiku")]),
        &mut remote,
    );

    let titles = plan_graph_titles(&app);
    assert_eq!(
        titles,
        vec!["Plan graph · v5".to_string()],
        "an older plan version must not overwrite the newer diagram: {titles:?}"
    );
    assert_eq!(
        app.swarm_plan_version,
        Some(5),
        "snapshot state must not regress to the older version"
    );

    // A recreated plan (version counter restarted) must still apply: low
    // versions are exempt from the regression guard.
    app.handle_server_event(
        swarm_plan_event(1, vec![swarm_plan_graph_item("fresh-1", "fresh plan")]),
        &mut remote,
    );
    assert_eq!(
        app.swarm_plan_version,
        Some(1),
        "a recreated plan starting over at v1 still applies"
    );
    assert_eq!(plan_graph_titles(&app), vec!["Plan graph · v1".to_string()]);
}

#[test]
fn test_swarm_plan_pushes_no_plan_graph_message_when_mermaid_disabled() {
    // Wiring-audit claim 4: with mermaid rendering disabled (opt-out, e.g.
    // JCODE_ENABLE_MERMAID=0) the SwarmPlan handler pushes no inline
    // plan-graph message (raw mermaid source would be noise), while the plan
    // snapshot state is still applied. Uses the scoped thread-local override
    // instead of mutating the process env, which would race parallel tests.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let count_before = app.display_messages().len();
    crate::tui::markdown::with_mermaid_rendering_override(Some(false), || {
        app.handle_server_event(
            swarm_plan_event(7, vec![swarm_plan_graph_item("haiku-1", "write a haiku")]),
            &mut remote,
        );
    });

    assert_eq!(
        app.display_messages().len(),
        count_before,
        "disabled mermaid rendering must suppress the inline plan graph message"
    );
    assert!(plan_graph_titles(&app).is_empty());
    assert_eq!(
        app.swarm_plan_version,
        Some(7),
        "plan snapshot state still applies even when the diagram is suppressed"
    );
    assert!(!app.swarm_plan_items.is_empty());
}
