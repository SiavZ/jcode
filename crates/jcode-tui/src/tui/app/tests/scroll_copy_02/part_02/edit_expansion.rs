// Purpose: Exercise rendered edit expansion with clicks, local keys and remote key encodings.
// Invariants: Expose truncated or hidden diffs in full and avoid collapsing an already expanded edit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: unicode_width [test]
use super::*;

#[test]
fn test_expand_badge_shortcut_toggles_inline_diff_and_pulses_key() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _terminal) = create_copy_test_app();
    app.diff_mode = crate::config::DiffDisplayMode::Inline;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('E'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    assert!(app.copy_badge_ui().key_active.is_some());
}

#[test]
fn test_expand_badge_shortcut_does_not_collapse_full_inline_diff() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _terminal) = create_copy_test_app();
    crate::tui::ui::clear_test_render_state_for_tests();
    app.diff_mode = crate::config::DiffDisplayMode::FullInline;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('E'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    // Every key press also polls config.toml. Another test's config reload can
    // land here and set its own notice.
    assert!(
        app.status_notice()
            .is_none_or(|notice| notice == "Config reloaded from disk"),
        "full-inline E shortcut should not run expand/collapse action"
    );
}

fn assert_rendered_expand_badge_shortcut_expands_to_full_diff(
    key_code: crossterm::event::KeyCode,
    modifiers: crossterm::event::KeyModifiers,
) {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(20);

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("more changes"),
        "expected collapsed diff:\n{rendered}"
    );
    assert!(
        rendered.contains("⇧E] expand"),
        "expected visible expand badge for collapsed edit diff:\n{rendered}"
    );
    assert!(
        rendered
            .lines()
            .any(|line| line.contains("╰─") && line.contains("⇧E] expand")),
        "expand badge should be on the footer:\n{rendered}"
    );
    assert!(
        !rendered
            .lines()
            .any(|line| line.contains("✓ edit") && line.contains("⇧E] expand"))
    );
    assert!(
        crate::tui::ui::visible_expand_edit_badge_line().is_some(),
        "rendering a visible expand badge should register its line"
    );

    app.handle_key_event(crossterm::event::KeyEvent::new(key_code, modifiers));
    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    assert!(
        app.copy_badge_ui().expand_feedback_line.is_some(),
        "activating a visible expand badge should persist the rendered badge line"
    );
    assert!(
        app.copy_badge_ui()
            .expand_feedback_is_active(std::time::Instant::now()),
        "activating a visible expand badge should arm transient visual feedback"
    );

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        !rendered.contains("more changes"),
        "expanded full inline diff should not be collapsed:\n{rendered}"
    );
    assert!(
        rendered.contains("⇧E] ✓ Expanded"),
        "expanded full inline diff should briefly show the activated expand badge like copy feedback:\n{rendered}"
    );
    assert!(
        rendered.contains("new line 19"),
        "expanded diff should include the previously hidden tail:\n{rendered}"
    );
}

#[test]
fn test_expand_badge_rendered_shortcut_expands_with_explicit_shift_event() {
    use crossterm::event::{KeyCode, KeyModifiers};

    // Matches the debug key injector and terminals that report Alt+Shift+E as a
    // lowercase char plus an explicit SHIFT modifier.
    assert_rendered_expand_badge_shortcut_expands_to_full_diff(
        KeyCode::Char('e'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    );
}

#[test]
fn test_expand_badge_rendered_shortcut_expands_with_alt_uppercase_event() {
    use crossterm::event::{KeyCode, KeyModifiers};

    // Matches terminals that encode Alt+Shift+E like the copy badge path:
    // Alt plus an uppercase character and no explicit SHIFT modifier.
    assert_rendered_expand_badge_shortcut_expands_to_full_diff(
        KeyCode::Char('E'),
        KeyModifiers::ALT,
    );
}

#[test]
fn test_expand_badge_rendered_shortcut_expands_with_alt_lowercase_event() {
    use crossterm::event::{KeyCode, KeyModifiers};

    // Matches terminals that lose the Shift bit and lowercase the character for
    // Alt+Shift+E. The fallback is intentionally scoped to the expand badge.
    assert_rendered_expand_badge_shortcut_expands_to_full_diff(
        KeyCode::Char('e'),
        KeyModifiers::ALT,
    );
}

#[test]
fn test_expand_badge_brackets_match_dim_shortcut_color() {
    let _render_lock = scroll_render_test_lock();
    let (app, mut terminal) = make_edit_badge_test_app(20);
    render_and_snap(&app, &mut terminal);
    let buf = terminal.backend().buffer();
    let area = *buf.area();
    for row in 0..area.height {
        let line = (0..area.width)
            .map(|col| buf[(col, row)].symbol())
            .collect::<String>();
        if let Some(end) = line.find("⇧E] expand") {
            let start = line[..end].rfind('[').expect("opening shortcut bracket");
            let opening = unicode_width::UnicodeWidthStr::width(&line[..start]) as u16;
            let key = unicode_width::UnicodeWidthStr::width(&line[..end]) as u16 + 1;
            let closing = key + 1;
            assert_ne!(buf[(key, row)].fg, ratatui::style::Color::Reset);
            assert_eq!(buf[(opening, row)].fg, buf[(key, row)].fg);
            assert_eq!(buf[(closing, row)].fg, buf[(key, row)].fg);
            return;
        }
    }
    panic!("expand shortcut must be visible");
}

#[test]
fn test_clicking_expand_edit_badge_expands_to_full_diff() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(20);
    render_and_snap(&app, &mut terminal);

    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let mut badge = None;
    'rows: for row in 0..area.height {
        let line = (0..area.width)
            .map(|col| buf[(col, row)].symbol())
            .collect::<String>();
        if let Some(byte) = line.find("⇧E] expand") {
            badge = Some((line[..byte].chars().count() as u16, row));
            break 'rows;
        }
    }
    let (column, row) = badge.expect("expand edit badge must be visible");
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

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    assert_eq!(
        app.status_notice(),
        Some("Expanded edit diffs · Diffs: Inline Full".to_string())
    );
}

#[test]
fn test_expand_badge_shortcut_works_while_diff_pane_focused() {
    use crossterm::event::{KeyCode, KeyModifiers};

    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(20);
    app.diff_pane_focus = true;

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("⇧E] expand"),
        "expected visible expand badge before shortcut:\n{rendered}"
    );

    app.handle_key_event(crossterm::event::KeyEvent::new(
        KeyCode::Char('E'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));

    assert_eq!(
        app.diff_mode,
        crate::config::DiffDisplayMode::FullInline,
        "diff pane focus should not swallow the visible expand badge shortcut"
    );
}

#[test]
fn test_remote_expand_badge_rendered_shortcut_expands_with_alt_uppercase_event() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(20);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("⇧E] expand"),
        "expected visible expand badge before remote key injection:\n{rendered}"
    );

    use crossterm::event::{KeyCode, KeyModifiers};
    rt.block_on(app.handle_remote_key(KeyCode::Char('E'), KeyModifiers::ALT, &mut remote))
        .unwrap();

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("new line 19"),
        "remote expand shortcut should reveal the full inline diff:\n{rendered}"
    );
}

#[test]
fn test_remote_expand_badge_rendered_shortcut_expands_with_alt_lowercase_event() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(20);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("⇧E] expand"),
        "expected visible expand badge before remote key injection:\n{rendered}"
    );

    use crossterm::event::{KeyCode, KeyModifiers};
    rt.block_on(app.handle_remote_key(KeyCode::Char('e'), KeyModifiers::ALT, &mut remote))
        .unwrap();

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains("new line 19"),
        "remote expand shortcut should reveal the full inline diff:\n{rendered}"
    );
}

#[test]
fn test_expand_badge_does_not_render_for_short_untruncated_edit_diff() {
    let _render_lock = scroll_render_test_lock();
    let (app, mut terminal) = make_edit_badge_test_app(2);

    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        !rendered.contains("⇧E] expand"),
        "short full-visible edit diff should not show expand badge:\n{rendered}"
    );
}

#[test]
fn test_expand_badge_renders_when_diffs_are_hidden() {
    let _render_lock = scroll_render_test_lock();
    for mode in [
        crate::config::DiffDisplayMode::Off,
        crate::config::DiffDisplayMode::File,
    ] {
        // Even a short diff is hidden outside inline mode, so the badge must
        // stay visible as the way back to it.
        let (mut app, mut terminal) = make_edit_badge_test_app(2);
        app.diff_mode = mode;
        let rendered = render_and_snap(&app, &mut terminal);
        assert!(
            rendered.contains("⇧E] expand"),
            "{mode:?} should keep the expand badge on edit rows:\n{rendered}"
        );
    }
}

#[test]
fn test_expand_badge_shortcut_opens_full_inline_from_non_inline_mode() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _terminal) = create_copy_test_app();
    app.display_messages.push(DisplayMessage::tool(
        "Edited demo.txt".to_string(),
        crate::message::ToolCall {
            id: "edit_1".to_string(),
            name: "edit".to_string(),
            input: serde_json::json!({
                "file_path": "demo.txt",
                "old_string": "old line\n",
                "new_string": "new line\n",
            }),
            intent: None,
            thought_signature: None,
        },
    ));
    app.bump_display_messages_version();
    app.diff_mode = crate::config::DiffDisplayMode::Off;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('E'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    assert!(app.copy_badge_ui().key_active.is_some());
}

#[test]
fn test_expand_badge_shortcut_uses_display_messages_when_edit_count_is_stale() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _terminal) = create_copy_test_app();
    app.display_messages.push(DisplayMessage::tool(
        "Edited demo.txt".to_string(),
        crate::message::ToolCall {
            id: "edit_1".to_string(),
            name: "edit".to_string(),
            input: serde_json::json!({
                "file_path": "demo.txt",
                "old_string": "old line\n",
                "new_string": "new line\n",
            }),
            intent: None,
            thought_signature: None,
        },
    ));
    app.bump_display_messages_version();
    app.diff_mode = crate::config::DiffDisplayMode::Off;
    app.display_edit_tool_message_count = 0;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));

    assert_eq!(app.diff_mode, crate::config::DiffDisplayMode::FullInline);
    assert!(app.input.is_empty(), "shortcut should not insert text");
}
