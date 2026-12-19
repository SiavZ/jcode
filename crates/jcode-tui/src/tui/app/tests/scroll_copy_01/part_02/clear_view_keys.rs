// Purpose: Render Ctrl+L before and after new output and pinned tasks.
// Invariants: Keep prior history in scrollback and the new prompt visible in the cleared viewport.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

/// Terminal-style Ctrl+L: after the clear the rendered messages area shows no
/// transcript body (the spacer fills the viewport; only the sticky
/// previous-prompt preview band may remain at the top), and scrolling up
/// brings the old content back, exactly like a terminal's
/// clear-with-scrollback.
#[test]
fn test_ctrl_l_renders_clear_screen_with_history_in_scrollback() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 0, 60);

    // Seed viewport geometry (viewport height, max scroll) with a real frame.
    let before = render_and_snap(&app, &mut terminal);
    assert!(
        before.contains("Intro line"),
        "sanity: transcript body is visible before Ctrl+L"
    );

    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    let after = render_and_snap(&app, &mut terminal);
    assert!(
        !after.contains("Intro line"),
        "after Ctrl+L no transcript body is visible:\n{after}"
    );

    // History is still there: scroll up a page and the content returns.
    for _ in 0..12 {
        app.scroll_up(3);
    }
    let scrolled = render_and_snap(&app, &mut terminal);
    assert!(
        scrolled.contains("Intro line"),
        "scrolling up reveals the pre-clear transcript:\n{scrolled}"
    );
}

#[test]
fn test_ctrl_l_keeps_fresh_view_after_new_prompt_and_output() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.push_display_message(DisplayMessage::user("OLD PROMPT MARKER"));
    app.push_display_message(DisplayMessage::assistant("OLD RESPONSE MARKER"));
    let backend = ratatui::backend::TestBackend::new(80, 25);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    render_and_snap(&app, &mut terminal);
    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    render_and_snap(&app, &mut terminal);

    app.push_display_message(DisplayMessage::user("FRESH PROMPT MARKER"));
    app.is_processing = true;
    app.streaming.streaming_text = "FRESH STREAM MARKER".to_string();
    let streaming = render_and_snap(&app, &mut terminal);
    assert!(streaming.contains("FRESH STREAM MARKER"), "{streaming}");
    assert!(!streaming.contains("OLD PROMPT MARKER"), "{streaming}");
    assert!(!streaming.contains("OLD RESPONSE MARKER"), "{streaming}");

    app.streaming.streaming_text.clear();
    app.is_processing = false;
    app.push_display_message(DisplayMessage::assistant("FRESH ANSWER MARKER"));
    for (width, height) in [(80, 25), (60, 40), (100, 20)] {
        terminal.backend_mut().resize(width, height);
        terminal.autoresize().unwrap();
        let after = render_and_snap(&app, &mut terminal);
        assert!(!after.contains("OLD PROMPT MARKER"), "{after}");
        assert!(!after.contains("OLD RESPONSE MARKER"), "{after}");
        assert!(after.contains("FRESH ANSWER MARKER"), "{after}");
        let prompt_row = after
            .lines()
            .position(|line| line.contains("FRESH PROMPT MARKER"));
        assert!(
            prompt_row.is_some_and(|row| row <= 2),
            "fresh prompt stays at top: {after}"
        );
    }

    // At 100x20 the header can leave one transcript row, which the
    // "Jump to bottom" pill covers once scrolled up. Check history in a
    // terminal tall enough to show it.
    terminal.backend_mut().resize(100, 40);
    terminal.autoresize().unwrap();
    app.scroll_up(usize::MAX);
    let history = render_and_snap(&app, &mut terminal);
    assert!(history.contains("OLD PROMPT MARKER"), "{history}");
    app.follow_chat_bottom();
    let restored = render_and_snap(&app, &mut terminal);
    assert!(!restored.contains("OLD PROMPT MARKER"), "{restored}");
    assert!(restored.contains("FRESH ANSWER MARKER"), "{restored}");
}

#[test]
fn test_ctrl_l_fresh_prompt_remains_visible_with_pinned_todos() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = scroll_render_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.pinned_todos_payload = Some(
        serde_json::json!({"todos": [
            pinned_band_todo("active", "Current task", "in_progress")
        ]})
        .to_string(),
    );
    app.push_display_message(DisplayMessage::assistant("OLD RESPONSE MARKER"));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 30)).unwrap();
    render_and_snap(&app, &mut terminal);
    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    app.push_display_message(DisplayMessage::user("FRESH PROMPT MARKER"));
    let after = render_and_snap(&app, &mut terminal);
    assert!(after.contains("Current task"), "{after}");
    assert!(after.contains("FRESH PROMPT MARKER"), "{after}");
    assert!(!after.contains("OLD RESPONSE MARKER"), "{after}");
}

/// Ctrl+L collapses the (entirely blank) messages viewport so the numbered
/// prompt indicator lands at the *top* of the screen, exactly like a terminal
/// after `clear`, instead of floating at the bottom under a screenful of
/// blanks. Scrolling up drops the spacer and immediately brings the transcript
/// back with the normal bottom-anchored layout.
#[test]
fn test_ctrl_l_puts_prompt_indicator_at_top_of_screen() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    let mut messages = Vec::new();
    for prompt in 0..4 {
        messages.push(DisplayMessage::user(format!("prompt number {prompt}")));
        messages.push(DisplayMessage::assistant(
            (0..15)
                .map(|line| format!("resp {prompt} line {line}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    app.display_messages = messages;
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;

    let backend = ratatui::backend::TestBackend::new(80, 25);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let before = render_and_snap(&app, &mut terminal);
    assert!(
        before.contains("resp 3 line 14"),
        "sanity: transcript is visible before Ctrl+L:\n{before}"
    );

    app.handle_key(KeyCode::Char('l'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        app.terminal_clear_collapsed(),
        "Ctrl+L enters the collapsed terminal-clear state"
    );

    let after = render_and_snap(&app, &mut terminal);
    let rows: Vec<&str> = after.lines().collect();
    let prompt_row = rows
        .iter()
        .position(|row| row.trim_end().ends_with('>'))
        .unwrap_or_else(|| panic!("no prompt indicator row found:\n{after}"));
    assert!(
        prompt_row <= 2,
        "prompt indicator should sit at the top after Ctrl+L, found on row \
         {prompt_row}:\n{after}"
    );
    assert!(
        !after.contains("resp 3 line 14"),
        "the transcript is cleared from the screen:\n{after}"
    );

    // Scrolling up leaves the collapsed state and brings history straight back
    // without first travelling through a viewport of blank spacer rows.
    app.scroll_up(5);
    assert!(
        !app.terminal_clear_collapsed(),
        "scrolling up exits the collapsed state"
    );
    let scrolled = render_and_snap(&app, &mut terminal);
    assert!(
        scrolled.contains("prompt number 0"),
        "scrolling up reveals the pre-clear transcript:\n{scrolled}"
    );
}
