// Purpose: Type translated characters, arm session routing and clear the terminal or current view.
// Invariants: Keep the session context intact and distinguish the scrollback spacer from a view reset.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn test_initial_state() {
    let app = create_test_app();

    assert!(!app.is_processing());
    assert!(app.input().is_empty());
    assert_eq!(app.cursor_pos(), 0);
    assert!(app.display_messages().is_empty());
    assert!(app.streaming_text().is_empty());
    assert_eq!(app.queued_count(), 0);
    assert!(matches!(app.status(), ProcessingStatus::Idle));
    assert!(app.elapsed().is_none());
}

#[test]
fn test_handle_key_typing() {
    let mut app = create_test_app();

    // Type "hello"
    app.handle_key(KeyCode::Char('h'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('e'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('l'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('l'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('o'), KeyModifiers::empty())
        .unwrap();

    assert_eq!(app.input(), "hello");
    assert_eq!(app.cursor_pos(), 5);
}

#[test]
fn test_handle_key_shift_slash_preserves_layout_translated_slash() {
    let mut app = create_test_app();

    app.handle_key(KeyCode::Char('/'), KeyModifiers::SHIFT)
        .unwrap();

    assert_eq!(app.input(), "/");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_handle_key_event_shift_slash_preserves_layout_translated_slash() {
    use crossterm::event::{KeyEvent, KeyEventKind};

    let mut app = create_test_app();

    app.handle_key_event(KeyEvent::new_with_kind(
        KeyCode::Char('/'),
        KeyModifiers::SHIFT,
        KeyEventKind::Press,
    ));

    assert_eq!(app.input(), "/");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_handle_key_control_alt_symbol_inserts_layout_translated_text() {
    let mut app = create_test_app();

    app.handle_key(
        KeyCode::Char('@'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    )
    .unwrap();

    assert_eq!(app.input(), "@");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_super_space_toggles_next_prompt_new_session_routing() {
    let mut app = create_test_app();

    app.handle_key(KeyCode::Char(' '), KeyModifiers::SUPER)
        .unwrap();
    assert!(app.route_next_prompt_to_new_session);
    assert_eq!(
        app.status_notice(),
        Some("Next prompt → new session".to_string())
    );

    app.handle_key(KeyCode::Char(' '), KeyModifiers::SUPER)
        .unwrap();
    assert!(!app.route_next_prompt_to_new_session);
    assert_eq!(
        app.status_notice(),
        Some("Next-prompt new session canceled".to_string())
    );
}

#[test]
fn test_meta_space_toggles_next_prompt_new_session_routing() {
    let mut app = create_test_app();

    // Some terminal keyboard protocols encode Command/Super as META.
    app.handle_key(KeyCode::Char(' '), KeyModifiers::META)
        .unwrap();
    assert!(app.route_next_prompt_to_new_session);
    assert_eq!(
        app.status_notice(),
        Some("Next prompt → new session".to_string())
    );
}

#[test]
fn test_alt_space_toggles_next_prompt_new_session_routing() {
    let mut app = create_test_app();

    // Option/Alt+Space mirrors Cmd/Super+Space so the fork hotkey works in
    // terminals where Cmd+Space is captured by the OS (e.g. Spotlight).
    app.handle_key(KeyCode::Char(' '), KeyModifiers::ALT)
        .unwrap();
    assert!(app.route_next_prompt_to_new_session);
    assert_eq!(
        app.status_notice(),
        Some("Next prompt → new session".to_string())
    );

    app.handle_key(KeyCode::Char(' '), KeyModifiers::ALT)
        .unwrap();
    assert!(!app.route_next_prompt_to_new_session);
    assert_eq!(
        app.status_notice(),
        Some("Next-prompt new session canceled".to_string())
    );
}

#[test]
fn test_handle_key_backspace() {
    let mut app = create_test_app();

    app.handle_key(KeyCode::Char('a'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('b'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();

    assert_eq!(app.input(), "a");
    assert_eq!(app.cursor_pos(), 1);
}

/// Ctrl+L is a terminal-style clear: a viewport-height blank spacer pushes
/// the transcript up into scrollback and the view snaps to the bottom, so
/// the screen looks empty while nothing is deleted. Provider context, the
/// draft, and the queue are untouched (/cls does the actual view wipe).
#[test]
fn test_ctrl_l_terminal_clear_adds_spacer_and_keeps_everything() {
    let mut app = create_test_app();
    app.diff_mode = crate::config::DiffDisplayMode::Off;
    app.input = "draft message".to_string();
    app.cursor_pos = app.input.len();
    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "remembered turn".to_string(),
            cache_control: None,
        }],
    );
    app.queued_messages.push("queued".to_string());
    app.display_messages = vec![DisplayMessage::system("visible chat".to_string())];
    app.bump_display_messages_version();
    app.scroll_offset = 25;
    app.auto_scroll_paused = true;
    crate::tui::ui::set_last_chat_viewport_height(30);
    let session_messages_before = app.session.messages.len();

    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();

    assert_eq!(app.scroll_offset, 0, "Ctrl+L snaps to the bottom");
    assert!(!app.auto_scroll_paused, "Ctrl+L resumes tail-follow");
    assert_eq!(
        app.display_messages().len(),
        2,
        "a spacer is appended; the transcript itself is NOT cleared"
    );
    assert_eq!(app.display_messages()[0].content, "visible chat");
    let spacer = &app.display_messages()[1];
    assert_eq!(spacer.role, "spacer");
    assert_eq!(spacer.content, "30", "spacer spans the viewport height");
    assert_eq!(app.session.messages.len(), session_messages_before);
    assert_eq!(app.input(), "draft message", "input draft must survive");
    assert_eq!(app.queued_messages.len(), 1, "queue must survive");
    assert!(!app.diagram_focus);
    assert!(!app.diff_pane_focus);

    // A second Ctrl+L on the already-clear screen must not stack another
    // blank page.
    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(
        app.display_messages().len(),
        2,
        "repeated Ctrl+L does not stack spacers"
    );

    crate::tui::ui::set_last_chat_viewport_height(0);
}

/// New content keeps the Ctrl+L boundary so the cleared view does not reset.
#[test]
fn test_ctrl_l_spacer_retained_when_new_content_arrives() {
    let mut app = create_test_app();
    app.display_messages = vec![DisplayMessage::system("old chat".to_string())];
    app.bump_display_messages_version();
    crate::tui::ui::set_last_chat_viewport_height(20);

    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.display_messages().len(), 2);
    assert_eq!(app.display_messages()[1].role, "spacer");

    app.push_display_message(DisplayMessage::user("new prompt"));

    let roles: Vec<&str> = app
        .display_messages()
        .iter()
        .map(|m| m.role.as_str())
        .collect();
    assert_eq!(
        roles,
        vec!["system", "spacer", "user"],
        "the clear boundary survives new content"
    );

    crate::tui::ui::set_last_chat_viewport_height(0);
}

/// Cmd+L (Super+L, from macOS terminals that forward Command) performs the
/// same terminal-style clear as Ctrl+L.
#[test]
fn test_cmd_l_terminal_clear_matches_ctrl_l() {
    let mut app = create_test_app();
    app.display_messages = vec![DisplayMessage::system("visible chat".to_string())];
    app.bump_display_messages_version();
    app.scroll_offset = 12;
    app.auto_scroll_paused = true;
    crate::tui::ui::set_last_chat_viewport_height(24);

    app.handle_key(KeyCode::Char('l'), KeyModifiers::SUPER)
        .unwrap();

    assert_eq!(app.scroll_offset, 0, "Cmd+L snaps to the bottom");
    assert!(!app.auto_scroll_paused, "Cmd+L resumes tail-follow");
    assert_eq!(app.display_messages().len(), 2);
    assert_eq!(app.display_messages()[1].role, "spacer");
    assert_eq!(app.display_messages()[1].content, "24");

    crate::tui::ui::set_last_chat_viewport_height(0);
}

/// `/cls` is the view-only clear: display goes away, context survives.
#[test]
fn test_cls_command_clears_view_but_keeps_context() {
    let mut app = create_test_app();
    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "remembered turn".to_string(),
            cache_control: None,
        }],
    );
    app.display_messages = vec![DisplayMessage::system("visible chat".to_string())];
    app.bump_display_messages_version();
    let session_id_before = app.session.id.clone();
    let session_messages_before = app.session.messages.len();

    app.input = "/cls".to_string();
    app.cursor_pos = app.input.len();
    app.submit_input();

    assert!(app.display_messages().is_empty(), "view should be cleared");
    assert_eq!(
        app.session.messages.len(),
        session_messages_before,
        "provider context must survive"
    );
    assert_eq!(
        app.session.id, session_id_before,
        "/cls must not start a fresh session (that is /clear)"
    );
}
