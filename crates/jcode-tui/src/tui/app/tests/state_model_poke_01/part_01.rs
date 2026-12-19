// Purpose: Classify oversized requests, trim images, rewind provider history and inspect workspace information.
// Invariants: Separate context and payload errors, drop oldest images first and keep numeric rewind targets literal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/side_pane_extent.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/streaming_rate.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// └── external: ratatui [test]
#[test]
fn test_context_limit_error_detection() {
    assert!(is_context_limit_error(
        "OpenAI API error 400: This model's maximum context length is 200000 tokens"
    ));
    assert!(is_context_limit_error(
        "request too large: prompt is too long for context window"
    ));
    assert!(!is_context_limit_error(
        "rate limit exceeded, retry after 20s"
    ));
}

#[test]
fn test_context_limit_error_detection_ntl_and_canonical_codes() {
    for error in [
        r#"HTTP 400: {"error":"The chat context is too large. Start a new chat or summarize the current one.","code":"prompt_too_large"}"#,
        "The chat context is too large. Start a new chat or summarize the current one.",
        "prompt_too_large",
        "context_length_exceeded",
        "CONTEXT_LENGTH_EXCEEDED",
    ] {
        assert!(is_context_limit_error(error), "{error}");
    }
}

#[test]
fn test_context_limit_error_detection_keeps_unrelated_size_failures_separate() {
    for error in [
        "HTTP 413: Payload Too Large",
        r#"HTTP 413: {"error":{"type":"request_too_large","message":"Request exceeds the maximum size"}}"#,
        "HTTP 400: image is too large",
        "HTTP 400: invalid image data",
        "HTTP 400: message exceeds the 50,000 character limit",
        "HTTP 400: invalid_request_error",
        "rate limit exceeded, retry after 20s",
    ] {
        assert!(!is_context_limit_error(error), "{error}");
    }
}

#[test]
fn test_request_payload_too_large_error_detection() {
    assert!(is_request_payload_too_large_error(
        "Anthropic API error (413 Payload Too Large): {\"error\":{\"type\":\"request_too_large\",\"message\":\"Request exceeds the maximum size\"}}"
    ));
    assert!(!is_request_payload_too_large_error(
        "rate limit exceeded, retry after 20s"
    ));
    // A plain token-context overflow is not a payload-size error.
    assert!(!is_request_payload_too_large_error(
        "This model's maximum context length is 200000 tokens"
    ));
}

#[test]
fn test_strip_oversized_images_drops_oldest_first() {
    use crate::message::ContentBlock;
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    let big = "a".repeat(8 * 1024 * 1024); // 8 MiB base64 image each
    for _ in 0..3 {
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: big.clone(),
            }],
        );
    }

    // 24 MiB of images, budget 12 MiB → drop the two oldest, keep the newest.
    let stripped = app
        .session
        .strip_oversized_images(crate::compaction::PAYLOAD_IMAGE_CHAR_BUDGET);
    assert_eq!(stripped, 2);
    assert!(matches!(
        app.session.messages[0].content[0],
        ContentBlock::Text { .. }
    ));
    assert!(matches!(
        app.session.messages[1].content[0],
        ContentBlock::Text { .. }
    ));
    assert!(matches!(
        app.session.messages[2].content[0],
        ContentBlock::Image { .. }
    ));
}

#[test]
fn test_rewind_truncates_provider_messages() {
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    for idx in 1..=3 {
        let text = format!("msg-{}", idx);
        app.add_provider_message(Message::user(&text));
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
        );
    }
    app.provider_session_id = Some("provider-session".to_string());
    app.session.provider_session_id = Some("provider-session".to_string());

    app.input = "/rewind 2".to_string();
    app.submit_input();

    assert_eq!(app.messages.len(), 2);
    assert_eq!(app.session.messages.len(), 2);
    assert!(matches!(
        &app.messages[1].content[0],
        ContentBlock::Text { text, .. } if text == "msg-2"
    ));
    assert!(app.provider_session_id.is_none());
    assert!(app.session.provider_session_id.is_none());
}

#[test]
fn test_rewind_undo_restores_truncated_messages() {
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    for idx in 1..=3 {
        let text = format!("msg-{}", idx);
        app.add_provider_message(Message::user(&text));
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
        );
    }
    app.provider_session_id = Some("provider-session".to_string());
    app.session.provider_session_id = Some("provider-session".to_string());

    app.input = "/rewind 1".to_string();
    app.submit_input();
    assert_eq!(app.session.visible_conversation_message_count(), 1);
    assert!(
        app.display_messages()
            .last()
            .expect("rewind notice")
            .content
            .contains("Undo anytime with /rewind undo")
    );

    app.input = "/rewind undo".to_string();
    app.submit_input();

    assert_eq!(app.session.visible_conversation_message_count(), 3);
    assert_eq!(app.messages.len(), 3);
    // Restoring messages must reseed the provider, not resume its discarded state.
    assert!(app.provider_session_id.is_none());
    assert!(app.session.provider_session_id.is_none());
    assert!(app.rewind_ui.local_provider_reset_pending);
    assert!(
        app.display_messages()
            .last()
            .expect("undo notice")
            .content
            .contains("✓ Undid rewind. Restored 2 messages.")
    );
}

#[test]
fn test_rewind_autocomplete_does_not_fuzzy_rewrite_numeric_targets() {
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    for idx in 1..=3 {
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("msg-{}", idx),
                cache_control: None,
            }],
        );
    }

    app.input = "/rewind 10".to_string();
    assert!(!app.autocomplete());
    assert_eq!(app.input, "/rewind 10");

    app.input = "/rewind 2".to_string();
    assert!(!app.autocomplete());
    assert_eq!(app.input, "/rewind 2");
}

#[test]
fn test_rewind_autocomplete_uses_visible_message_count() {
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "<system-reminder>hidden</system-reminder>".to_string(),
            cache_control: None,
        }],
    );
    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "visible".to_string(),
            cache_control: None,
        }],
    );

    assert_eq!(app.session.messages.len(), 2);
    assert_eq!(app.session.visible_conversation_message_count(), 1);

    app.input = "/rewind ".to_string();
    let suggestions = app.get_suggestions_for(&app.input);
    assert_eq!(
        suggestions,
        vec![("/rewind 1".to_string(), "Rewind to this message")]
    );
}

#[test]
fn test_workspace_info_widget_appears_in_visual_debug_frame_when_enabled() {
    let _render_lock = scroll_render_test_lock();

    let mut app = create_test_app();
    app.workspace_client.reset_for_tests();
    app.centered = true;
    app.display_messages = vec![
        DisplayMessage::system("Workspace widget render test".to_string()),
        DisplayMessage::assistant("Short content keeps room for info widgets.".to_string()),
    ];
    app.bump_display_messages_version();

    let current_session = app.session.id.clone();
    app.workspace_client.enable(
        Some(current_session.as_str()),
        &[current_session.clone(), "workspace_peer".to_string()],
    );

    crate::tui::visual_debug::enable();
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create terminal");
    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("draw failed");

    let frame = crate::tui::visual_debug::latest_frame().expect("frame capture");
    let widget = frame
        .layout
        .widget_placements
        .iter()
        .find(|placement| placement.kind == "workspace")
        .expect("workspace widget placement");

    assert_eq!(widget.side, "right");
    assert!(
        widget.rect.width > 0,
        "workspace widget width should be non-zero"
    );
    assert!(
        widget.rect.height > 0,
        "workspace widget height should be non-zero"
    );
    assert!(
        frame
            .info_widgets
            .as_ref()
            .expect("info widget capture")
            .placements
            .iter()
            .any(|placement| placement.kind == "workspace"),
        "workspace widget should be present in info widget capture"
    );

    crate::tui::visual_debug::disable();
    app.workspace_client.reset_for_tests();
}

#[path = "part_01/side_pane_extent.rs"]
mod side_pane_extent;

#[path = "part_01/composer_keys.rs"]
mod composer_keys;
#[path = "part_01/diagram_layout.rs"]
mod diagram_layout;
#[path = "part_01/panel_scroll.rs"]
mod panel_scroll;
#[path = "part_01/streaming_rate.rs"]
mod streaming_rate;
