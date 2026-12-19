// Purpose: Check editing across remote keys, picker filters, disconnection, transcripts and history recall.
// Invariants: Copy leaves the draft intact and replaced text invalidates stale selections.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_input_selection_cut_and_copy() {
    let clipboard = CapturedClipboard::new();
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.input = "hello big world".to_string();
    app.set_input_selection(6, 9);
    rt.block_on(app.handle_remote_key(KeyCode::Char('c'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert!(app.quit_pending.is_none(), "Ctrl+C over a selection copies");
    assert_eq!(clipboard.text().as_deref(), Some("big"));

    rt.block_on(app.handle_remote_key(KeyCode::Char('x'), KeyModifiers::SUPER, &mut remote))
        .unwrap();
    assert_eq!(app.input, "hello  world");

    app.set_input_selection(0, 5);
    rt.block_on(app.handle_remote_key(KeyCode::Char('y'), KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.input, "y  world");
}

#[test]
fn test_picker_filter_selection_paste_space_is_inserted() {
    for command in ["/model", "/models", "/login"] {
        let mut app = create_test_app();
        app.input = format!("{command} foo");
        app.set_input_selection(command.len() + 1, app.input.len());
        super::super::input::handle_text_paste(&mut app, " ".to_string());
        assert_eq!(app.input, format!("{command}  "));
    }
}

#[test]
fn test_picker_filter_selection_paste_space_undo_restores_filter() {
    for command in ["/model", "/models", "/login"] {
        let mut app = create_test_app();
        app.input = format!("{command} foo");
        app.set_input_selection(command.len() + 1, app.input.len());
        super::super::input::handle_text_paste(&mut app, " ".to_string());
        app.undo_input_change();
        assert_eq!(app.input, format!("{command} foo"));
    }
}

#[test]
fn test_disconnected_selection_delete_removes_selected_text() {
    for key in [KeyCode::Backspace, KeyCode::Delete] {
        let mut app = create_test_app();
        app.input = "hello big world".to_string();
        app.set_input_selection(6, 9);
        super::super::remote::handle_disconnected_key(&mut app, key, KeyModifiers::empty())
            .unwrap();
        assert_eq!(app.input, "hello  world");
    }
}

#[test]
fn test_disconnected_shift_arrow_extends_selection() {
    let mut app = create_test_app();
    app.input = "hello big world".to_string();
    app.cursor_pos = 6;
    super::super::remote::handle_disconnected_key(&mut app, KeyCode::Right, KeyModifiers::SHIFT)
        .unwrap();
    assert_eq!(app.input_selection(), Some((6, 7)));
}

#[test]
fn test_disconnected_selection_copy_preserves_draft() {
    let clipboard = CapturedClipboard::new();
    let mut app = create_test_app();
    app.input = "hello big world".to_string();
    app.set_input_selection(6, 9);
    super::super::remote::handle_disconnected_key(
        &mut app,
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
    )
    .unwrap();
    assert_eq!(
        (
            app.input.as_str(),
            clipboard.text(),
            app.quit_pending.is_none()
        ),
        ("hello big world", Some("big".to_string()), true)
    );
}

#[test]
fn test_disconnected_selection_cut_copies_only_selected_text() {
    let clipboard = CapturedClipboard::new();
    let mut app = create_test_app();
    app.input = "hello big world".to_string();
    app.set_input_selection(6, 9);
    super::super::remote::handle_disconnected_key(
        &mut app,
        KeyCode::Char('x'),
        KeyModifiers::CONTROL,
    )
    .unwrap();
    assert_eq!(
        (app.input.as_str(), clipboard.text()),
        ("hello  world", Some("big".to_string()))
    );
}

#[test]
fn test_input_transcript_update_drops_stale_selection() {
    let mut app = create_test_app();
    app.input = "hello big world".to_string();
    app.set_input_selection(6, 9);

    super::super::remote::apply_transcript_event(
        &mut app,
        " dictated".to_string(),
        crate::protocol::TranscriptMode::Append,
    );
    assert_eq!(app.input, "hello big world dictated");
    assert_eq!(app.input_selection(), None);

    app.handle_key(KeyCode::Char('!'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "hello big world dictated!");

    app.set_input_selection(0, 5);
    super::super::remote::apply_transcript_event(
        &mut app,
        "replacement text".to_string(),
        crate::protocol::TranscriptMode::Replace,
    );
    assert_eq!(app.input_selection(), None);
    app.handle_key(KeyCode::Char('!'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "replacement text!");
}

#[test]
fn test_input_history_recall_drops_stale_selection() {
    let mut app = create_test_app();
    app.persisted_prompt_history = Some(vec!["an older prompt".to_string()]);
    app.input = "hello big world".to_string();
    app.set_input_selection(6, 9);

    // Call the recall directly: any code path that swaps the draft (not just
    // the Ctrl+Up key, whose catch-all already drops the selection) must not
    // leave a stale anchor pointing into the new text.
    assert!(super::super::input::handle_prompt_history_navigation(
        &mut app,
        KeyCode::Up,
        KeyModifiers::CONTROL,
    ));
    assert_eq!(app.input, "an older prompt");
    assert_eq!(app.input_selection(), None);

    app.handle_key(KeyCode::Char('!'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "an older prompt!");
}
