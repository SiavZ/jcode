// Purpose: Close side panels in fullscreen, inline and file diff modes.
// Invariants: Return focus to the composer when possible and keep a remaining file diff scrollable.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_side_panel_close_keeps_inline_diff_visible_and_restores_composer() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = make_edit_badge_test_app(30);
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    // Diffs stay in the transcript. Only the side-panel page owns a pane.
    app.diff_mode = crate::config::DiffDisplayMode::FullInline;
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.diff_pane_focus = true;

    render_and_snap(&app, &mut terminal);
    let pane = crate::tui::ui::last_layout_snapshot()
        .unwrap()
        .diff_pane_area
        .unwrap();

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: pane.right() - 2,
        row: pane.y,
        modifiers: KeyModifiers::empty(),
    });

    assert!(app.side_panel.focused_page().is_none());
    assert!(
        !app.diff_pane_visible(),
        "inline diffs must not allocate a pane"
    );
    assert!(
        !app.diff_pane_focus,
        "closed pane must release composer focus"
    );
    let text = render_and_snap(&app, &mut terminal);
    assert!(
        crate::tui::ui::last_layout_snapshot()
            .unwrap()
            .diff_pane_area
            .is_none()
    );
    assert!(
        text.contains("new line 0"),
        "inline diff must remain visible:\n{text}"
    );
    app.handle_key(KeyCode::Char('j'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "j", "typing must return to the composer");
    assert_eq!(app.diff_pane_scroll, 0, "no hidden pane should scroll");
    app.input = "/side".to_string();
    app.submit_input();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert!(
        app.diff_pane_visible(),
        "reopening should reveal the retained page"
    );
    assert!(
        !app.diff_pane_focus,
        "revealing a page must not steal composer focus"
    );
    app.handle_key(KeyCode::Char('k'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, "k", "reopening must preserve normal typing");
}

#[test]
fn test_fullscreen_side_panel_header_close_restores_chat() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.side_panel_fullscreen = true;
    app.diff_pane_focus = true;

    let backend = ratatui::backend::TestBackend::new(80, 16);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    render_and_snap(&app, &mut terminal);
    let pane = crate::tui::ui::last_layout_snapshot()
        .unwrap()
        .diff_pane_area
        .unwrap();
    let close_column = pane.right() - 2;
    let close_label = (pane.right() - 8..pane.right())
        .map(|x| {
            terminal.backend().buffer()[(x, pane.y)]
                .symbol()
                .to_string()
        })
        .collect::<String>();
    assert_eq!(close_label, " [close]");

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: close_column,
        row: pane.y,
        modifiers: KeyModifiers::empty(),
    });

    assert!(app.side_panel.focused_page().is_none());
    assert!(!app.side_panel_fullscreen);
    assert!(!app.diff_pane_focus);
}

#[test]
fn test_side_panel_close_in_file_mode_without_edits_restores_composer() {
    let _render_lock = scroll_render_test_lock();
    for close_with_button in [true, false] {
        let mut app = create_test_app();
        app.diagram_mode = crate::config::DiagramDisplayMode::None;
        app.diagram_pane_enabled = false;
        app.diff_mode = crate::config::DiffDisplayMode::File;
        app.side_panel = test_side_panel_snapshot("plan", "Plan");
        app.diff_pane_focus = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 16)).unwrap();
        render_and_snap(&app, &mut terminal);
        if close_with_button {
            let pane = crate::tui::ui::last_layout_snapshot()
                .unwrap()
                .diff_pane_area
                .unwrap();
            app.handle_mouse_event(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: pane.right() - 2,
                row: pane.y,
                modifiers: KeyModifiers::empty(),
            });
        } else {
            app.input = "/side off".to_string();
            app.submit_input();
        }
        assert!(!app.diff_pane_visible());
        assert!(
            !app.diff_pane_focus,
            "invisible pane must not capture input"
        );
        render_and_snap(&app, &mut terminal);
        assert!(
            crate::tui::ui::last_layout_snapshot()
                .unwrap()
                .diff_pane_area
                .is_none()
        );
        app.handle_key(KeyCode::Char('j'), KeyModifiers::empty())
            .unwrap();
        assert_eq!(app.input, "j", "normal typing must reach the composer");
        app.input = "/side on".to_string();
        app.submit_input();
        assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    }
}

#[test]
fn test_side_panel_close_keeps_visible_file_diff_focused_and_scrollable() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _) = make_edit_badge_test_app(30);
    // The File diff cache is process-global and keyed by path and message
    // index. Sibling tests render shorter `demo.txt` edits at the same index,
    // so use a path of our own to always render this 30-line diff.
    if let Some(tool) = app.display_messages[1].tool_data.as_mut() {
        tool.input["file_path"] = serde_json::json!("side-close-file-diff.txt");
    }
    app.bump_display_messages_version();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diff_mode = crate::config::DiffDisplayMode::File;
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.diff_pane_focus = true;

    let backend = ratatui::backend::TestBackend::new(80, 16);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    render_and_snap(&app, &mut terminal);
    let pane = crate::tui::ui::last_layout_snapshot()
        .unwrap()
        .diff_pane_area
        .unwrap();

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: pane.right() - 2,
        row: pane.y,
        modifiers: KeyModifiers::empty(),
    });

    assert!(app.side_panel.focused_page().is_none());
    assert!(app.diff_pane_visible(), "File diff should remain visible");
    assert!(app.diff_pane_focus, "visible File diff should retain focus");
    render_and_snap(&app, &mut terminal);
    app.handle_key(KeyCode::Char('j'), KeyModifiers::empty())
        .unwrap();
    assert!(
        app.diff_pane_scroll > 0,
        "j should still scroll the File diff"
    );
}
