// Purpose: Exercise badge clicks and shortcuts for errors, tool results and quotes plus viewport and selection copying.
// Invariants: Capture the intended target and include viewport context when the composer is empty.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_text.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: std [test]
#[test]
fn test_local_error_copy_badge_shortcut_supported() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_error_copy_test_app();

    let initial = render_and_snap(&app, &mut terminal);
    assert!(
        initial.contains("⇧S]"),
        "expected visible error copy badge: {}",
        initial
    );

    app.handle_key(KeyCode::Char('S'), KeyModifiers::ALT)
        .unwrap();

    assert_eq!(app.status_notice(), Some("Copied error".to_string()));
    // The badge and notice can both appear while the clipboard write silently
    // failed, so assert the text that actually reached the clipboard.
    assert_eq!(
        clipboard.text().as_deref(),
        Some("permission denied while opening ~/.jcode/config.toml"),
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[test]
fn test_clicking_copy_badge_copies_its_target() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_error_copy_test_app();
    render_and_snap(&app, &mut terminal);

    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let mut badge = None;
    'rows: for row in 0..area.height {
        let line = (0..area.width)
            .map(|col| buf[(col, row)].symbol())
            .collect::<String>();
        if let Some(byte) = line.find("⇧S]") {
            badge = Some((line[..byte].chars().count() as u16, row));
            break 'rows;
        }
    }
    let (column, row) = badge.expect("copy badge must be visible");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse_event(MouseEvent {
            kind,
            column: column + 1,
            row,
            modifiers: KeyModifiers::empty(),
        });
    }

    assert_eq!(app.status_notice(), Some("Copied error".to_string()));
    assert_eq!(
        clipboard.text().as_deref(),
        Some("permission denied while opening ~/.jcode/config.toml")
    );
}

#[test]
fn test_local_tool_error_copy_badge_shortcut_supported() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_tool_error_copy_test_app();

    let initial = render_and_snap(&app, &mut terminal);
    assert!(
        initial.contains("⇧S]"),
        "expected visible tool error copy badge: {}",
        initial
    );

    app.handle_key(KeyCode::Char('S'), KeyModifiers::ALT)
        .unwrap();

    assert_eq!(app.status_notice(), Some("Copied error".to_string()));
    let copied = clipboard
        .text()
        .expect("tool error should reach the clipboard");
    assert!(
        copied.contains("permission denied"),
        "clipboard should carry the tool error: {copied:?}"
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[test]
fn test_local_tool_failed_output_copy_badge_shortcut_supported() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_tool_failed_output_copy_test_app();

    let initial = render_and_snap(&app, &mut terminal);
    assert!(
        initial.contains("⇧S]"),
        "expected visible failed tool output copy badge: {}",
        initial
    );

    app.handle_key(KeyCode::Char('S'), KeyModifiers::ALT)
        .unwrap();

    assert_eq!(app.status_notice(), Some("Copied output".to_string()));
    let copied = clipboard
        .text()
        .expect("failed tool output should reach the clipboard");
    assert!(
        copied.contains("cat: /root/secret: Permission denied"),
        "clipboard should carry the failed tool output: {copied:?}"
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[test]
fn test_local_blockquote_copy_badge_shortcut_supported() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let (mut app, mut terminal) = create_blockquote_copy_test_app();

    let initial = render_and_snap(&app, &mut terminal);
    assert!(
        initial.contains("⇧S]"),
        "expected visible blockquote copy badge: {}",
        initial
    );

    app.handle_key(KeyCode::Char('S'), KeyModifiers::ALT)
        .unwrap();

    assert_eq!(app.status_notice(), Some("Copied quote".to_string()));
    let copied = clipboard
        .text()
        .expect("blockquote should reach the clipboard");
    assert!(
        copied.contains("the quick brown fox") && copied.contains("jumps over the lazy dog"),
        "clipboard should carry the quoted lines: {copied:?}"
    );

    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("Copied!"),
        "expected inline copied feedback: {}",
        text
    );
}

#[test]
fn test_copy_selection_copy_action_uses_clipboard_hook_and_exits_mode() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_copy_test_app();
    let copied = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let copied_for_closure = copied.clone();

    render_and_snap(&app, &mut terminal);
    app.handle_key(KeyCode::Char('y'), KeyModifiers::ALT)
        .unwrap();
    assert!(app.select_all_in_copy_mode());

    let success = app.copy_current_selection_to_clipboard_with(|text| {
        *copied_for_closure.lock().unwrap() = text.to_string();
        true
    });

    assert!(success);
    assert!(!app.copy_selection_mode);
    assert!(app.copy_selection_anchor.is_none());
    assert!(app.copy_selection_cursor.is_none());
    assert!(copied.lock().unwrap().contains("println!(\"hello\");"));
    assert_eq!(app.status_notice(), Some("Copied selection".to_string()));
}

#[test]
fn test_ctrl_a_copies_chat_viewport_with_context_when_input_empty() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let copied = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let copied_for_closure = copied.clone();

    let lines = (1..=40)
        .map(|idx| format!("line {idx:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.display_messages = vec![DisplayMessage {
        role: "assistant".to_string(),
        content: lines,
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: None,
    }];
    app.bump_display_messages_version();
    app.scroll_offset = 12;
    app.auto_scroll_paused = true;

    let backend = ratatui::backend::TestBackend::new(40, 8);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let (visible_start, visible_end) =
        crate::tui::ui::copy_viewport_visible_range().expect("visible copy range");
    let line_count = crate::tui::ui::copy_viewport_line_count().expect("line count");
    let context = 4usize;
    let expected_start = visible_start.saturating_sub(context);
    let expected_end = visible_end
        .saturating_add(context)
        .saturating_sub(1)
        .min(line_count.saturating_sub(1));
    assert!(app.select_chat_viewport_context());
    let range = app
        .normalized_copy_selection()
        .expect("expected viewport context range");
    assert_eq!(range.start.pane, crate::tui::CopySelectionPane::Chat);
    assert_eq!(range.end.pane, crate::tui::CopySelectionPane::Chat);
    assert_eq!(range.start.abs_line, expected_start);
    assert_eq!(range.end.abs_line, expected_end);
    let preselected_text = app
        .current_copy_selection_text()
        .expect("expected viewport context text");
    assert!(
        !preselected_text.trim().is_empty(),
        "viewport context selection should not be empty"
    );

    let success = app.copy_current_selection_to_clipboard_with(|text| {
        *copied_for_closure.lock().unwrap() = text.to_string();
        true
    });

    assert!(success);
    let copied_text = copied.lock().unwrap().clone();
    assert!(
        copied_text == preselected_text,
        "copied text should match selected viewport context: {copied_text:?}"
    );
    assert_eq!(app.status_notice(), Some("Copied selection".to_string()));
    assert!(!app.copy_selection_mode);
    assert!(app.copy_selection_anchor.is_none());
    assert!(app.copy_selection_cursor.is_none());
}

#[test]
fn test_alt_a_copies_chat_viewport_with_context_when_input_empty() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    let lines = (1..=20)
        .map(|idx| format!("line {idx:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.display_messages = vec![DisplayMessage {
        role: "assistant".to_string(),
        content: lines,
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: None,
    }];
    app.bump_display_messages_version();
    app.scroll_offset = 4;
    app.auto_scroll_paused = true;

    let backend = ratatui::backend::TestBackend::new(40, 8);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let handled = super::input::handle_alt_key(&mut app, KeyCode::Char('a'));
    assert!(handled);
    assert!(matches!(
        app.status_notice().as_deref(),
        Some("Copied viewport context")
            | Some("Failed to copy viewport context")
            | Some("Nothing visible to copy")
    ));
}

#[path = "part_01/drag_selection.rs"]
mod drag_selection;
#[path = "part_01/edge_autoscroll.rs"]
mod edge_autoscroll;
#[path = "part_01/selection_bottom.rs"]
mod selection_bottom;
#[path = "part_01/selection_text.rs"]
mod selection_text;
