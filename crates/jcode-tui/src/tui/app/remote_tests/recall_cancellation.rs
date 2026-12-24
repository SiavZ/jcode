// Purpose: Exercise Ctrl+Up and a shell command with a closed writer, and Ctrl+Up with a local-only queue.
// Invariants: Preserve recalled drafts on cancellation failure and skip cancellation for purely local work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests/recall_cancellation.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
#[test]
fn remote_ctrl_up_preserves_recalled_draft_when_server_writer_is_broken() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.is_processing = true;
    app.pending_soft_interrupts.push("already sent followup".to_string());
    app.queued_messages.push("local queued followup".to_string());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.close_dummy_peer();
        let result = app.handle_remote_key(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::CONTROL,
            &mut remote,
        ).await;
        assert!(result.is_ok(), "cancellation failure must not close the TUI: {result:?}");
        assert!(app.input.contains("already sent followup"));
        assert!(app.input.contains("local queued followup"));
        assert!(app.queued_messages.is_empty());
        assert!(app.display_messages().iter().any(|message| message.content.contains("server interrupt cancellation failed")));
    });
}

#[test]
fn remote_shell_command_returns_to_the_composer_when_server_writer_is_broken() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.input = "!ls".to_string();
    app.cursor_pos = app.input.len();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        remote.close_dummy_peer();
        let result = app
            .handle_remote_key(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::empty(),
                &mut remote,
            )
            .await;
        assert!(
            result.is_ok(),
            "a failed shell command must not close the TUI: {result:?}"
        );
        assert_eq!(app.input, "!ls");
        assert!(!app.is_processing);
        let messages = app.display_messages();
        assert!(messages.iter().all(|message| message.role != "user"));
        assert!(
            messages
                .iter()
                .any(|message| message.content.contains("Failed to send shell command"))
        );
    });
}

#[test]
fn remote_ctrl_up_does_not_cancel_server_interrupts_for_local_only_queue() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.is_processing = true;
    app.queued_messages.push("local only".to_string());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.close_dummy_peer();
        let request_id = remote.next_request_id_for_test();
        app.handle_remote_key(
            crossterm::event::KeyCode::Up,
            crossterm::event::KeyModifiers::CONTROL,
            &mut remote,
        ).await.unwrap();
        assert_eq!(app.input, "local only");
        assert_eq!(remote.next_request_id_for_test(), request_id);
        assert!(!app.display_messages().iter().any(|message| message.content.contains("server interrupt cancellation failed")));
    });
}
