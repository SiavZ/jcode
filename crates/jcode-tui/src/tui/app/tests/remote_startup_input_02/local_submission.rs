// Purpose: Check ordering of submitted messages, queue controls, automatic pokes and transfers.
// Invariants: Commit streaming text before new input and copy todos with only compacted context on transfer.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: crossterm [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_submit_input_adds_message() {
    let mut app = create_test_app();

    // Type and submit
    app.handle_key(KeyCode::Char('h'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('i'), KeyModifiers::empty())
        .unwrap();
    app.submit_input();

    // Check message was added to display
    assert_eq!(app.display_messages().len(), 1);
    assert_eq!(app.display_messages()[0].role, "user");
    assert_eq!(app.display_messages()[0].content, "hi");

    // Check processing state
    assert!(app.is_processing());
    assert!(app.pending_turn);
    assert!(app.session_save_pending);
    assert!(matches!(app.status(), ProcessingStatus::Sending));
    assert!(app.elapsed().is_some());

    // Input should be cleared
    assert!(app.input().is_empty());
}

#[test]
fn test_submit_input_commits_pending_streaming_assistant_text_before_user_message() {
    let mut app = create_test_app();
    app.display_messages.push(DisplayMessage::tool(
        "file contents",
        crate::message::ToolCall {
            id: "tool_read".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file_path": "src/main.rs"}),
            intent: None,
            thought_signature: None,
        },
    ));
    app.bump_display_messages_version();
    app.streaming.streaming_text = "Here is the final paragraph".to_string();
    // Mirror the real streaming caller: append any paced chunk the buffer reveals.
    // The paced StreamBuffer may reveal part of the text immediately, so commit
    // (below) must still flush the remainder.
    let ops = app.stream_buffer.push_text(" that was still buffered.");
    app.apply_stream_ops(ops);

    app.input = "follow up".to_string();
    app.cursor_pos = app.input.len();
    app.submit_input();

    assert_eq!(app.display_messages().len(), 3);
    assert_eq!(app.display_messages()[0].role, "tool");
    assert_eq!(app.display_messages()[1].role, "assistant");
    assert_eq!(
        app.display_messages()[1].content,
        "Here is the final paragraph that was still buffered."
    );
    assert_eq!(app.display_messages()[2].role, "user");
    assert_eq!(app.display_messages()[2].content, "follow up");
    assert!(app.streaming_text().is_empty());
    assert!(app.stream_buffer.is_empty());
}

#[test]
fn test_queue_message_while_processing() {
    let mut app = create_test_app();
    app.queue_mode = true;

    // Simulate processing state
    app.is_processing = true;

    // Type a message
    app.handle_key(KeyCode::Char('t'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('e'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('s'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('t'), KeyModifiers::empty())
        .unwrap();

    // Press Enter should queue, not submit
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    assert_eq!(app.queued_count(), 1);
    assert!(app.input().is_empty());

    // Queued messages are stored in queued_messages, not display_messages
    assert_eq!(app.queued_messages()[0], "test");
    assert!(app.display_messages().is_empty());
}

#[test]
fn test_ctrl_tab_toggles_queue_mode() {
    let mut app = create_test_app();

    assert!(!app.queue_mode);

    app.handle_key(KeyCode::Char('t'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.queue_mode);

    app.handle_key(KeyCode::Char('t'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(!app.queue_mode);
}

#[test]
fn test_auto_poke_starts_enabled_by_default() {
    // Hold the shared env lock with a clean home so a concurrent test that
    // saves `features.auto_poke = false` cannot leak into this app's config.
    with_temp_jcode_home(|| {
        let app = create_test_app();

        assert!(app.auto_poke_incomplete_todos);
    });
}

#[test]
fn test_ctrl_p_toggles_auto_poke_locally() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();

        assert!(app.auto_poke_incomplete_todos);

        app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(!app.auto_poke_incomplete_todos);
        assert_eq!(app.status_notice(), Some("Poke: OFF".to_string()));

        app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(app.auto_poke_incomplete_todos);
        assert_eq!(app.status_notice(), Some("Poke: ON".to_string()));
        assert!(app.display_messages().iter().any(|msg| {
            msg.content
                .contains("Auto-poke enabled. Nothing unfinished right now")
        }));
    });
}

#[test]
fn test_transfer_command_queues_pause_while_processing_locally() {
    let mut app = create_test_app();
    app.is_processing = true;

    super::super::commands::handle_transfer_command_local(&mut app);

    assert!(app.pending_transfer_request);
    let pause_message = super::super::commands::transfer_pause_message();
    assert_eq!(
        app.interleave_message.as_deref(),
        Some(pause_message.as_str())
    );
    assert_eq!(
        app.status_notice(),
        Some("Transfer queued after current turn".to_string())
    );
}

#[test]
fn local_prompt_fork_inherits_active_plan() {
    with_temp_jcode_home(|| {
        let app = create_test_app();
        let plan = crate::todo::TodoPlan {
            title: Some("Local fork".into()),
            ..Default::default()
        };
        crate::todo::save_plan(&app.session.id, &plan).unwrap();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                content: "Keep this work".into(),
                status: "in_progress".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let (child, _) = super::super::commands_review::clone_session_for_prompt(&app).unwrap();
        assert_eq!(crate::todo::load_plan(&child).unwrap(), plan);
        assert_eq!(
            crate::todo::load_todos(&child).unwrap()[0].content,
            "Keep this work"
        );
    });
}

#[test]
fn test_create_transfer_session_from_parent_copies_todos_and_uses_compacted_context_only() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.session.working_dir = Some("/tmp".to_string());
        app.session.model = Some("test-model".to_string());
        app.session.provider_key = Some("test-provider".to_string());
        app.session.system_prompt = Some("custom transfer prompt".to_string());
        app.session.messages.push(crate::session::StoredMessage {
            id: "msg-1".to_string(),
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "full transcript should not be copied".to_string(),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
        let transfer_compaction = crate::session::StoredCompactionState {
            summary_text: "Compacted handoff summary".to_string(),
            openai_encrypted_content: None,
            covers_up_to_turn: 1,
            original_turn_count: 1,
            compacted_count: 0,
        };
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Carry this forward".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: vec!["parent-build-task".to_string()],
            }],
        )
        .expect("save todos");

        let (child_id, _) = super::super::commands::create_transfer_session_from_parent(
            &app.session.id,
            &app.session,
            Some(transfer_compaction.clone()),
        )
        .expect("create transfer session");
        let child = crate::session::Session::load(&child_id).expect("load child session");
        let child_todos = crate::todo::load_todos(&child_id).expect("load child todos");

        assert_eq!(child.parent_id.as_deref(), Some(app.session.id.as_str()));
        assert!(child.messages.is_empty());
        assert_eq!(child.compaction.as_deref(), Some(&transfer_compaction));
        assert_eq!(child.model.as_deref(), Some("test-model"));
        assert_eq!(child.provider_key.as_deref(), Some("test-provider"));
        assert_eq!(child.system_prompt, app.session.system_prompt);
        assert_eq!(child.working_dir.as_deref(), Some("/tmp"));
        assert_eq!(child_todos.len(), 1);
        assert_eq!(child_todos[0].content, "Carry this forward");
        assert!(child_todos[0].waiting_on.is_empty());
        assert_eq!(
            crate::todo::load_todos(&app.session.id).unwrap()[0].waiting_on,
            ["parent-build-task"]
        );
        for prompt in [None, Some("")] {
            app.session.system_prompt = prompt.map(str::to_string);
            let (child_id, _) = super::super::commands::create_transfer_session_from_parent(
                &app.session.id,
                &app.session,
                None,
            )
            .expect("create transfer session with optional prompt");
            let child = crate::session::Session::load(&child_id).expect("load child session");
            assert_eq!(child.system_prompt, app.session.system_prompt);
        }
    });
}
