// Purpose: Exercise repeated pastes, edited placeholders and expansion on submission.
// Invariants: Only the newest intact marker for identical text expands in place.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/paste_ownership_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: crossterm [test]
#[test]
fn test_handle_paste_multi_line() {
    let mut app = create_test_app();

    app.handle_paste("line 1\nline 2\nline 3".to_string());

    // Small paste (< 5 lines) is inlined directly
    assert_eq!(app.input(), "line 1\nline 2\nline 3");
    assert!(app.pasted_contents.is_empty());
}

#[test]
fn test_handle_paste_large() {
    let mut app = create_test_app();

    app.handle_paste("a\nb\nc\nd\ne".to_string());

    // Large paste (5+ lines) uses placeholder
    assert_eq!(app.input(), "[pasted 5 lines]");
    assert_eq!(app.pasted_contents.len(), 1);
}

#[test]
fn test_paste_again_expands_placeholder_in_place() {
    let mut app = create_test_app();
    let big = "α\nβ\nγ\nδ\nε".to_string();

    app.handle_paste(big.clone());
    app.handle_key(KeyCode::Char('!'), KeyModifiers::empty())
        .unwrap();
    app.handle_paste(big.clone());

    assert_eq!(app.input(), format!("{big}!"));
    assert_eq!(app.cursor_pos, big.len());
    assert!(app.pasted_contents.is_empty());
}

#[test]
fn test_paste_again_with_different_text_still_collapses() {
    let mut app = create_test_app();

    app.handle_paste("a\nb\nc\nd\ne".to_string());
    app.handle_paste("f\ng\nh\ni\nj".to_string());

    assert_eq!(app.input(), "[pasted 5 lines][pasted 5 lines]");
    assert_eq!(app.pasted_contents.len(), 2);
}

#[test]
fn test_paste_again_expands_matching_placeholder_not_newer_same_sized_paste() {
    let mut app = create_test_app();
    let first = "a\nb\nc\nd\ne".to_string();
    let second = "f\ng\nh\ni\nj".to_string();

    app.handle_paste(first.clone());
    app.handle_key(KeyCode::Char(' '), KeyModifiers::empty())
        .unwrap();
    app.handle_paste(second.clone());
    app.handle_paste(first.clone());

    assert_eq!(app.input(), format!("{first} [pasted 5 lines]"));
    assert_eq!(app.cursor_pos, first.len());
    let visible_input = app.input().to_string();
    assert_eq!(
        crate::tui::app::input::expand_paste_placeholders(&app, &visible_input),
        format!("{first} {second}")
    );
    assert_eq!(app.pasted_contents, vec![second]);
}

#[test]
fn test_paste_again_expands_only_most_recent_identical_placeholder() {
    let mut app = create_test_app();
    let big = "a\nb\nc\nd\ne".to_string();

    app.set_input_for_test("[pasted 5 lines] [pasted 5 lines]");
    app.pasted_contents = vec![big.clone(), big.clone()];
    app.handle_paste(big.clone());

    assert_eq!(app.input(), format!("[pasted 5 lines] {big}"));
    assert_eq!(app.pasted_contents, vec![big]);
}

#[test]
fn test_paste_again_does_not_expand_an_edited_placeholder() {
    let mut app = create_test_app();
    let big = "a\nb\nc\nd\ne".to_string();

    app.handle_paste(big.clone());
    app.handle_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();
    app.handle_paste(big);

    assert_eq!(
        app.input(),
        "[pasted 5 lines[pasted 5 lines]",
        "an edited placeholder must not be mistaken for the original"
    );
    assert_eq!(
        app.pasted_contents.len(),
        1,
        "editing releases the old hidden paste payload"
    );
}

#[test]
fn test_paste_expansion_on_submit() {
    let mut app = create_test_app();

    // Type prefix, paste large content, type suffix
    app.handle_key(KeyCode::Char('A'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char(':'), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char(' '), KeyModifiers::empty())
        .unwrap();
    // Paste 5 lines to trigger placeholder
    app.handle_paste("1\n2\n3\n4\n5".to_string());
    app.handle_key(KeyCode::Char(' '), KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Char('B'), KeyModifiers::empty())
        .unwrap();

    // Input shows placeholder
    assert_eq!(app.input(), "A: [pasted 5 lines] B");

    // Submit expands placeholder
    app.submit_input();

    // Sent transcript renders the actual pasted content, while the composer above stayed compact.
    assert_eq!(app.display_messages().len(), 1);
    assert_eq!(app.display_messages()[0].content, "A: 1\n2\n3\n4\n5 B");

    // Model receives expanded content (actual pasted text). Local sessions keep the
    // provider message cache lazy, so inspect the materialized provider view.
    let provider_messages = app.materialized_provider_messages();
    let user_message = provider_messages
        .iter()
        .rev()
        .find(|message| message.role == Role::User)
        .expect("expected submitted user message");
    match &user_message.content[0] {
        crate::message::ContentBlock::Text { text, .. } => {
            assert_eq!(text, "A: 1\n2\n3\n4\n5 B");
        }
        _ => panic!("Expected Text content block"),
    }

    // Pasted contents should be cleared
    assert!(app.pasted_contents.is_empty());
}

#[test]
fn test_multiple_pastes() {
    let mut app = create_test_app();

    // Small pastes are inlined
    app.handle_paste("first".to_string());
    app.handle_key(KeyCode::Char(' '), KeyModifiers::empty())
        .unwrap();
    app.handle_paste("second\nline".to_string());

    // Both small pastes inlined directly
    assert_eq!(app.input(), "first second\nline");
    assert!(app.pasted_contents.is_empty());

    app.submit_input();
    // Display and model both get the same content (no expansion needed)
    assert_eq!(app.display_messages()[0].content, "first second\nline");
    let provider_messages = app.materialized_provider_messages();
    let user_message = provider_messages
        .iter()
        .rev()
        .find(|message| message.role == Role::User)
        .expect("expected submitted user message");
    match &user_message.content[0] {
        crate::message::ContentBlock::Text { text, .. } => {
            assert_eq!(text, "first second\nline");
        }
        _ => panic!("Expected Text content block"),
    }
}
