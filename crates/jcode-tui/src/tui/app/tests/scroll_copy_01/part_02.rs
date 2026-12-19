// Purpose: Navigate multiline drafts and history and trigger copy badges with alternate key encodings.
// Invariants: Preserve draft restoration and undo history and accept remote and uppercase copy shortcuts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/remote_prompt_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
#[test]
fn test_prompt_jump_ctrl_digit_is_recency_rank_in_app() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 20);

    // Seed max scroll estimates before key handling.
    render_and_snap(&app, &mut terminal);

    let (prompt_up_code, prompt_up_mods) = prompt_up_key(&app);
    app.handle_key(prompt_up_code, prompt_up_mods).unwrap();
    assert!(app.scroll_offset > 0);

    // Ctrl+5 now means "5th most-recent prompt" (clamped to oldest).
    app.handle_key(KeyCode::Char('5'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.scroll_offset > 0);
}

#[test]
fn test_scroll_cmd_j_k_fallback_in_app() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 20);

    // Seed max scroll estimates before key handling.
    render_and_snap(&app, &mut terminal);

    let (up_code, up_mods) = scroll_up_fallback_key(&app);
    let (down_code, down_mods) = scroll_down_fallback_key(&app);

    app.handle_key(up_code, up_mods).unwrap();
    assert!(app.auto_scroll_paused);
    assert!(app.scroll_offset > 0);
    let after_up = app.scroll_offset;

    app.handle_key(down_code, down_mods).unwrap();
    assert!(app.scroll_offset <= after_up);
}

#[test]
fn test_empty_prompt_up_down_browses_previous_prompts() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("first prompt"),
        DisplayMessage::assistant("first response"),
        DisplayMessage::user("second prompt"),
    ];
    app.bump_display_messages_version();

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.input, "second prompt");
    assert_eq!(app.cursor_pos, app.input.len());

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.input, "first prompt");

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.input, "first prompt");

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "second prompt");

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert!(app.input.is_empty());
    assert_eq!(app.cursor_pos, 0);
}

#[test]
fn test_ctrl_up_browses_history_when_no_pending_message() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("first prompt"),
        DisplayMessage::assistant("first response"),
        DisplayMessage::user("second prompt"),
    ];
    app.bump_display_messages_version();

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "second prompt");

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "first prompt");
}

#[test]
fn test_prompt_history_up_does_not_replace_unmatched_draft() {
    let mut app = create_test_app();
    app.display_messages = vec![DisplayMessage::user("previous prompt")];
    app.input = "draft".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();

    assert_eq!(app.input, "draft");
    assert_eq!(app.cursor_pos, "draft".len());
}

#[test]
fn test_multiline_prompt_up_down_moves_cursor_within_input() {
    let mut app = create_test_app();
    app.input = "abc\ndefg\nxy".to_string();
    app.cursor_pos = "abc\nde".len();

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.cursor_pos, "ab".len());

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.cursor_pos, "abc\nde".len());

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.cursor_pos, app.input.len());
}

#[test]
fn test_multiline_history_prompt_prioritizes_cursor_until_boundary() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("older prompt"),
        DisplayMessage::assistant("older response"),
        DisplayMessage::user("line one\nline two"),
    ];
    app.input = "line one\nline two".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.input, "line one\nline two");
    assert_eq!(app.cursor_pos, "line one".len());

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(app.input, "older prompt");
    assert_eq!(app.cursor_pos, app.input.len());
}

#[test]
fn test_ctrl_up_down_always_browses_prompt_history() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("older prompt"),
        DisplayMessage::assistant("older response"),
        DisplayMessage::user("line one\nline two"),
    ];
    app.input = "line one\nline two".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "older prompt");
    assert_eq!(app.cursor_pos, app.input.len());

    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.input, "line one\nline two");
    assert_eq!(app.cursor_pos, app.input.len());

    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.input.is_empty());
}

#[test]
fn test_ctrl_up_from_draft_restores_it_walking_back_down() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("older prompt"),
        DisplayMessage::assistant("older response"),
        DisplayMessage::user("newer prompt"),
    ];
    app.input = "draft line one\ndraft line two".to_string();
    app.cursor_pos = "draft line".len();

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "newer prompt");

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "older prompt");

    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.input, "newer prompt");

    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.input, "draft line one\ndraft line two");
    assert_eq!(app.cursor_pos, "draft line".len());

    // The draft is handed back once; walking off the end again clears.
    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    app.input = "newer prompt".to_string();
    app.history_draft = None;
    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.input.is_empty());
}

#[test]
fn test_ctrl_up_from_draft_can_be_undone() {
    let mut app = create_test_app();
    app.display_messages = vec![DisplayMessage::user("previous prompt")];
    app.input = "draft".to_string();
    app.cursor_pos = 2;

    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    assert_eq!(app.input, "previous prompt");

    app.handle_key(KeyCode::Char('z'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.input, "draft");
    assert_eq!(app.cursor_pos, 2);
}

#[test]
fn test_undo_after_ctrl_up_drops_stale_history_draft() {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("older prompt"),
        DisplayMessage::assistant("older response"),
        DisplayMessage::user("newer prompt"),
    ];
    app.input = "v1".to_string();
    app.cursor_pos = app.input.len();

    // Ctrl+Up stashes the draft; Ctrl+Z brings it back.
    app.handle_key(KeyCode::Up, KeyModifiers::CONTROL).unwrap();
    app.handle_key(KeyCode::Char('z'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.input, "v1");

    // The user keeps editing, then accepts a match through Ctrl+R.
    app.input = "v2".to_string();
    app.cursor_pos = app.input.len();
    app.handle_key(KeyCode::Char('r'), KeyModifiers::CONTROL)
        .unwrap();
    for c in "newer".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "newer prompt");

    // The stale draft from before the edit must not come back.
    app.handle_key(KeyCode::Down, KeyModifiers::CONTROL)
        .unwrap();
    assert_ne!(app.input, "v1");
}

#[test]
fn test_local_copy_badge_shortcut_accepts_alt_uppercase_encoding() {
    let _render_lock = scroll_render_test_lock();
    // Route the copy into the in-process sink so this passes on a headless
    // runner instead of hitting the real OS clipboard.
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_copy_test_app();

    render_and_snap(&app, &mut terminal);

    app.handle_key(KeyCode::Char('S'), KeyModifiers::ALT)
        .unwrap();

    let copied = clipboard
        .text()
        .expect("code block should reach the clipboard");
    assert!(
        copied.contains("println!(\"hello\");"),
        "clipboard should carry the code block: {copied:?}"
    );
    let notice = app.status_notice().unwrap_or_default();
    assert!(
        notice == "Copied rust",
        "expected copy notice, got: {}",
        notice
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[test]
fn test_remote_copy_badge_shortcut_supported() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_copy_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    render_and_snap(&app, &mut terminal);

    rt.block_on(app.handle_remote_key(KeyCode::Char('S'), KeyModifiers::ALT, &mut remote))
        .unwrap();

    let copied = clipboard
        .text()
        .expect("code block should reach the clipboard");
    assert!(
        copied.contains("println!(\"hello\");"),
        "clipboard should carry the code block: {copied:?}"
    );
    let notice = app.status_notice().unwrap_or_default();
    assert!(
        notice == "Copied rust",
        "expected copy notice, got: {}",
        notice
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[path = "part_02/clear_view_keys.rs"]
mod clear_view_keys;
#[path = "part_02/draft_undo.rs"]
mod draft_undo;
#[path = "part_02/remote_prompt_keys.rs"]
mod remote_prompt_keys;
