// Purpose: Check footer statistics, queue separation, terminal file drops and session restoration.
// Invariants: Avoid recording subscription price estimates as spend and preserve file and image ownership before command routing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/paste_ownership_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tempfile [test]
#[test]
fn test_build_turn_footer_prices_subscription_without_recording_spend() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude".into());
    app.remote_provider_model = Some("claude-sonnet-4-6".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    app.streaming.streaming_output_tokens = 1_000;
    assert!(
        app.build_turn_footer(None)
            .unwrap()
            .ends_with("≈$0.0150 at API rates")
    );
    assert_eq!(app.cost.total_cost, 0.0);
}

#[test]
fn test_build_turn_footer_combines_compact_duration_with_streaming_stats() {
    let mut app = create_test_app();
    app.streaming.streaming_input_tokens = 210_000;
    app.streaming.streaming_output_tokens = 440;
    app.streaming.streaming_tps_collect_output = true;
    app.streaming.streaming_total_output_tokens = 440;
    app.streaming.streaming_tps_observed_output_tokens = 440;
    app.streaming.streaming_tps_observed_elapsed = Duration::from_secs(220);

    let footer = app
        .build_turn_footer(Some(316.1))
        .expect("footer with stats");

    assert!(
        footer.starts_with("5m 16s · "),
        "unexpected footer: {footer}"
    );
    assert!(footer.contains(" tps"), "unexpected footer: {footer}");
    assert!(footer.contains("↑210k ↓440"), "unexpected footer: {footer}");
}

#[test]
fn test_processing_status_display() {
    let status = ProcessingStatus::Sending;
    assert!(matches!(status, ProcessingStatus::Sending));

    let status = ProcessingStatus::Streaming;
    assert!(matches!(status, ProcessingStatus::Streaming));

    let status = ProcessingStatus::RunningTool("bash".to_string());
    if let ProcessingStatus::RunningTool(name) = status {
        assert_eq!(name, "bash");
    } else {
        panic!("Expected RunningTool");
    }
}

#[test]
fn test_skill_invocation_not_queued() {
    let mut app = create_test_app();

    // Type a slash invocation for a skill that does not exist. The name must
    // not collide with a built-in slash command (`/test` is the verification
    // orchestrator now), so use an obviously bogus skill name.
    for ch in "/nosuchskill".chars() {
        app.handle_key(KeyCode::Char(ch), KeyModifiers::empty())
            .unwrap();
    }

    app.submit_input();

    // Should show error for unknown skill, not start processing
    assert!(!app.pending_turn);
    assert!(!app.is_processing);
    // Should have an error message about unknown skill
    assert_eq!(app.display_messages().len(), 1);
    assert_eq!(app.display_messages()[0].role, "error");
}

#[test]
fn test_multiple_queued_messages() {
    let mut app = create_test_app();
    app.is_processing = true;

    // Queue first message
    for c in "first".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::CONTROL)
        .unwrap();

    // Queue second message
    for c in "second".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::CONTROL)
        .unwrap();

    // Queue third message
    for c in "third".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::CONTROL)
        .unwrap();

    assert_eq!(app.queued_count(), 3);
    assert_eq!(app.queued_messages()[0], "first");
    assert_eq!(app.queued_messages()[1], "second");
    assert_eq!(app.queued_messages()[2], "third");
    assert!(app.input().is_empty());
}

#[test]
fn test_queue_message_combines_on_send() {
    let mut app = create_test_app();

    // Queue two messages directly
    app.queued_messages.push("message one".to_string());
    app.queued_messages.push("message two".to_string());

    // Take and combine (simulating what process_queued_messages does)
    let combined = std::mem::take(&mut app.queued_messages).join("\n\n");

    assert_eq!(combined, "message one\n\nmessage two");
    assert!(app.queued_messages.is_empty());
}

#[test]
fn test_interleave_message_separate_from_queue() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.queue_mode = false; // Default mode: Enter=interleave, Ctrl+Enter=queue

    // Type and submit via Enter (should interleave, not queue)
    for c in "urgent".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    // Should be in interleave_message, not queued
    assert_eq!(app.interleave_message.as_deref(), Some("urgent"));
    assert_eq!(app.queued_count(), 0);

    // Now queue one
    for c in "later".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::CONTROL)
        .unwrap();

    // Interleave unchanged, one message queued
    assert_eq!(app.interleave_message.as_deref(), Some("urgent"));
    assert_eq!(app.queued_count(), 1);
    assert_eq!(app.queued_messages()[0], "later");
}

#[test]
fn test_handle_paste_single_line() {
    let mut app = create_test_app();

    app.handle_paste("hello world".to_string());

    // Small paste (< 5 lines) is inlined directly
    assert_eq!(app.input(), "hello world");
    assert_eq!(app.cursor_pos(), 11);
    assert!(app.pasted_contents.is_empty()); // No placeholder storage needed
}

#[test]
fn test_terminal_file_drop_submits_as_user_input_instead_of_a_skill() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dropped notes.txt");
    std::fs::write(&file, b"notes").unwrap();
    let dropped = file.display().to_string();

    app.handle_paste(dropped.clone());
    assert_eq!(app.input(), dropped);

    app.submit_input();

    assert!(
        app.is_processing,
        "the dropped file path should start a turn"
    );
    assert!(
        app.display_messages()
            .iter()
            .all(|message| message.role != "error"),
        "a dropped absolute path must not produce an unknown-skill error"
    );
    let submitted = app
        .session
        .messages
        .last()
        .expect("submitted file path message");
    assert!(matches!(
        submitted.content.as_slice(),
        [ContentBlock::Text { text, .. }] if text == &file.display().to_string()
    ));
}

#[test]
fn test_terminal_escaped_file_drop_normalizes_the_path() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dropped notes.txt");
    std::fs::write(&file, b"notes").unwrap();
    let escaped = file.display().to_string().replace(' ', "\\ ");

    app.handle_paste(escaped);

    assert_eq!(app.input(), file.display().to_string());
}

#[test]
fn test_terminal_file_drop_with_followup_text_stays_normal_input() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("report.md");
    std::fs::write(&file, b"report").unwrap();
    let prompt = format!("{} please review this file", file.display());
    app.set_input_for_test(prompt.clone());

    app.submit_input();

    assert!(app.is_processing, "the file prompt should start a turn");
    assert!(
        app.display_messages()
            .iter()
            .all(|message| message.role != "error"),
        "a path followed by instructions must not be parsed as a skill"
    );
    let submitted = app
        .session
        .messages
        .last()
        .expect("submitted file prompt message");
    assert!(matches!(
        submitted.content.as_slice(),
        [ContentBlock::Text { text, .. }] if text == &prompt
    ));
}

#[test]
fn test_mixed_file_and_image_drop_keeps_file_and_attaches_image() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes with spaces.txt");
    let image = dir.path().join("screenshot.png");
    std::fs::write(&file, b"notes").unwrap();
    std::fs::write(&image, crate::tui::app::input::tiny_png_bytes_for_test()).unwrap();
    let dropped = format!(
        "{} {}",
        file.display().to_string().replace(' ', "\\ "),
        image.display()
    );

    app.handle_paste(dropped);

    assert_eq!(app.input(), format!("\"{}\" [image 1]", file.display()));
    assert_eq!(app.pending_images.len(), 1);
    assert_eq!(app.pending_images[0].0, "image/png");
}

#[test]
fn test_terminal_image_drop_attaches_image_instead_of_routing_as_a_skill() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("dropped screenshot.png");
    std::fs::write(&image, crate::tui::app::input::tiny_png_bytes_for_test()).unwrap();

    app.handle_paste(image.display().to_string());

    assert_eq!(app.input(), "[image 1]");
    assert_eq!(app.pending_images.len(), 1);
    assert_eq!(app.pending_images[0].0, "image/png");
    assert!(
        app.display_messages()
            .iter()
            .all(|message| message.role != "error")
    );
}

#[test]
fn test_typed_absolute_image_path_promotes_before_slash_routing() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("dropped photo.png");
    std::fs::write(&image, crate::tui::app::input::tiny_png_bytes_for_test()).unwrap();
    app.set_input_for_test(image.display().to_string());

    assert!(crate::tui::app::input::promote_dropped_images(&mut app));
    assert_eq!(app.input(), "[image 1]");
    assert_eq!(app.pending_images.len(), 1);
    assert_eq!(app.pending_images[0].0, "image/png");
}

#[test]
fn test_incremental_terminal_drop_promotes_immediately_when_path_completes() {
    let mut app = create_test_app();
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("instant.png");
    std::fs::write(&image, crate::tui::app::input::tiny_png_bytes_for_test()).unwrap();

    for ch in image.display().to_string().chars() {
        crate::tui::app::input::handle_text_input(&mut app, &ch.to_string());
    }

    assert_eq!(app.input(), "[image 1]");
    assert_eq!(app.pending_images.len(), 1);
}

include!("paste_ownership_tests.rs");

#[test]
fn test_restore_session_adds_reload_message() {
    with_temp_jcode_home(|| {
        use crate::session::Session;

        let mut app = create_test_app();

        // Create and save a session with a fake provider_session_id
        let mut session = Session::create(None, None);
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: "test message".to_string(),
                cache_control: None,
            }],
        );
        session.provider_session_id = Some("fake-uuid".to_string());
        let session_id = session.id.clone();
        session.save().unwrap();

        // Restore the session
        app.restore_session(&session_id);

        // Should have the original message + reload success message in display
        assert_eq!(app.display_messages().len(), 2);
        assert_eq!(app.display_messages()[0].role, "user");
        assert_eq!(app.display_messages()[0].content, "test message");
        assert_eq!(app.display_messages()[1].role, "system");
        assert!(
            app.display_messages()[1]
                .content
                .contains("Reload complete - continuing.")
        );

        // Local restore keeps provider messages lazy until the next active turn.
        assert_eq!(app.messages.len(), 0);
        assert_eq!(
            app.session.debug_memory_profile()["provider_messages_cache"]["count"],
            0
        );

        // Provider session ID should be cleared (Claude sessions don't persist across restarts)
        assert!(app.provider_session_id.is_none());

        // Clean up
        let _ = std::fs::remove_file(crate::session::session_path(&session_id).unwrap());
    });
}

#[test]
fn test_restore_session_with_selfdev_reload_tool_result_queues_continuation() {
    with_temp_jcode_home(|| {
        use crate::session::Session;

        let mut app = create_test_app();

        let mut session = Session::create(None, None);
        session.add_message(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "tool_selfdev_reload".to_string(),
                content: "Reload initiated. Process restarting...".to_string(),
                is_error: Some(false),
            }],
        );
        let session_id = session.id.clone();
        session.save().unwrap();

        app.restore_session(&session_id);

        assert!(
            app.hidden_queued_system_messages
                .iter()
                .any(|message| message.contains("Continue exactly where you left off"))
        );
        assert!(app.pending_turn);
        assert!(matches!(app.status, ProcessingStatus::Sending));

        let _ = std::fs::remove_file(crate::session::session_path(&session_id).unwrap());
    });
}

#[test]
fn test_system_reminder_goes_to_transcript_not_system_prompt() {
    let mut app = create_test_app();
    let before = app.build_system_prompt_split(None);
    app.append_turn_system_reminder(Some(
        "Your session was interrupted by a server reload. Continue where you left off.".to_string(),
    ));

    let after = app.build_system_prompt_split(None);
    assert_eq!(before.static_part, after.static_part);
    assert_eq!(before.dynamic_part, after.dynamic_part);
    let last = app.session.messages.last().expect("reminder message");
    assert_eq!(
        last.display_role,
        Some(crate::session::StoredDisplayRole::System)
    );
    let text = match &last.content[0] {
        ContentBlock::Text { text, .. } => text.clone(),
        other => panic!("unexpected block {other:?}"),
    };
    assert!(text.starts_with("<system-reminder>"));
    assert!(text.contains("Continue where you left off."));

    let count = app.session.messages.len();
    app.append_turn_system_reminder(Some("   ".to_string()));
    app.append_turn_system_reminder(None);
    assert_eq!(app.session.messages.len(), count);
}

#[test]
fn test_recover_session_without_tools_preserves_debug_and_canary_flags() {
    let mut app = create_test_app();
    app.session.is_debug = true;
    app.session.is_canary = true;
    app.session.testing_build = Some("self-dev".to_string());
    app.session.working_dir = Some("/tmp/jcode-test".to_string());
    let old_session_id = app.session.id.clone();

    app.recover_session_without_tools();

    assert_ne!(app.session.id, old_session_id);
    assert_eq!(
        app.session.parent_id.as_deref(),
        Some(old_session_id.as_str())
    );
    assert!(app.session.is_debug);
    assert!(app.session.is_canary);
    assert_eq!(app.session.testing_build.as_deref(), Some("self-dev"));
    assert_eq!(app.session.working_dir.as_deref(), Some("/tmp/jcode-test"));

    let _ = std::fs::remove_file(crate::session::session_path(&app.session.id).unwrap());
}

#[path = "startup_update_progress.rs"]
mod startup_update_progress;

#[path = "reload_input_state.rs"]
mod reload_input_state;
