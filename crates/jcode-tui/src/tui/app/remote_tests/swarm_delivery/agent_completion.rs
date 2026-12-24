// Purpose: Check that agent completion wakes and handoffs show as swarm rows.
// Invariants: A wake is never a user prompt and never acknowledges identical client input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/agent_completion.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
#[test]
fn agent_completion_wakes_never_become_user_prompts() {
    use crate::tui::DisplayMessage;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let content = "Agent jaguar finished their work and is ready for more.\n\nRecent output (automatically captured):\nAll tests passed.\n\nUse assign_task to give them more work.";
    app.push_display_message(DisplayMessage::swarm(
        "Swarm · jaguar",
        jcode_tui_messages::collapse_long_swarm_content(content),
    ));
    let before = app.display_messages().len();
    for (index, role) in [None, Some("user"), Some("system")].into_iter().enumerate() {
        handle_server_event(
            &mut app,
            soft_interrupt_injected(content, role),
            &mut remote,
        );
        assert_eq!(app.display_messages().last().unwrap().role, "swarm");
        assert_eq!(app.display_messages().len(), before + index + 1);
    }
    app.replace_display_messages(vec![
        DisplayMessage::user("actual user prompt"),
        DisplayMessage::user(content),
        DisplayMessage::system("Agent owl stopped.\n\nNo recent assistant output was captured. Use summary/read_context to inspect results or stop to remove them."),
        DisplayMessage::user("Agent jaguar finished their work and is ready for more."),
    ]);
    let roles: Vec<_> = app
        .display_messages()
        .iter()
        .map(|m| m.role.as_str())
        .collect();
    assert_eq!(roles, ["user", "swarm", "swarm", "user"]);
}

#[test]
fn agent_completion_wakes_do_not_acknowledge_identical_client_input() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let content = "Agent jaguar completed their work.\n\nFinal response:\nTests passed.";
    for role in [None, Some("user")] {
        app.pending_soft_interrupts.push(content.into());
        handle_server_event(
            &mut app,
            soft_interrupt_injected(content, role),
            &mut remote,
        );
        assert_eq!(app.display_messages().last().unwrap().role, "swarm");
        assert_eq!(app.pending_soft_interrupts, [content]);

        handle_server_event(
            &mut app,
            ServerEvent::SoftInterruptInjected {
                content: content.into(),
                display_role: role.map(str::to_owned),
                point: "A".into(),
                tools_skipped: None,
                client_ids: vec!["client-paste".into()],
            },
            &mut remote,
        );
        assert_eq!(app.display_messages().last().unwrap().role, "user");
        assert!(app.pending_soft_interrupts.is_empty());
    }
}

#[test]
fn lane_aware_completion_handoff_is_a_swarm_row() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let content = "Agent jaguar finished their work and is ready for more.\n\nLane plan:\nPhase 1 · security: 1/2 completed\n- [pending] Live acceptance\n\nFinal response:\nOffline tests passed. Live acceptance unverified.";
    handle_server_event(
        &mut app,
        soft_interrupt_injected(content, None),
        &mut remote,
    );
    let message = app.display_messages().last().unwrap();
    assert_eq!(message.role, "swarm");
    assert!(
        crate::tui::app::remote_notifications::swarm_display_full_body(&message.content)
            .contains("[pending] Live acceptance")
    );
}
