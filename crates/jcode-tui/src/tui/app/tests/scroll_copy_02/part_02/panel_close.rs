// Purpose: Close and reopen document panels across refresh, split view and keyboard events.
// Invariants: Retain the selected document while hidden and ignore drags ending over the close button.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_side_panel_header_close_hides_without_deleting_page() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.side_panel = test_side_panel_snapshot("plan", "Plan");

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
    let header = (pane.x..pane.right())
        .map(|x| {
            terminal.backend().buffer()[(x, pane.y)]
                .symbol()
                .to_string()
        })
        .collect::<String>();
    assert!(!header.contains("fullscre"), "clipped header: {header}");

    let redraw = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: close_column,
        row: pane.y,
        modifiers: KeyModifiers::empty(),
    });
    assert!(!redraw);
    assert!(app.side_panel.focused_page().is_none());
    assert_eq!(app.side_panel.pages[0].id, "plan");
    assert_eq!(
        app.status_notice(),
        Some(crate::tui::ui::SIDE_PANEL_DISMISSED_HINT.to_string())
    );

    app.set_side_panel_snapshot(test_side_panel_snapshot("plan", "Updated plan"));
    assert!(app.side_panel.focused_page().is_none());
    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(app.side_panel.focused_page().unwrap().title, "Updated plan");
}

#[test]
fn test_side_command_repeated_close_preserves_selected_document() {
    with_temp_jcode_home(|| {
        for format in [
            crate::side_panel::SidePanelPageFormat::Markdown,
            crate::side_panel::SidePanelPageFormat::Pdf,
        ] {
            let mut app = create_test_app();
            app.side_panel = test_side_panel_snapshot("first", "First");
            let mut selected = app.side_panel.pages[0].clone();
            selected.id = "selected".to_string();
            selected.title = "Selected".to_string();
            selected.format = format;
            selected.content = "```mermaid\ngraph TD\nA --> B\n```".to_string();
            if format == crate::side_panel::SidePanelPageFormat::Pdf {
                selected.pdf_data = Some("JVBERi0xLjQK".to_string());
            }
            app.side_panel.pages.push(selected.clone());
            app.side_panel.focused_page_id = Some(selected.id.clone());
            for _ in 0..3 {
                for command in ["/side", "/side off", "/side off"] {
                    app.input = command.to_string();
                    app.submit_input();
                    assert!(app.side_panel.focused_page().is_none());
                    assert!(app.side_panel_user_hidden);
                    assert_eq!(app.last_side_panel_focus_id.as_deref(), Some("selected"));
                }
                let mut update = app.side_panel.clone();
                update.focused_page_id = Some("first".to_string());
                app.set_side_panel_snapshot(update);
                assert!(app.side_panel.focused_page().is_none());
                app.input = "/side".to_string();
                app.submit_input();
                assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("selected"));
                assert_eq!(app.side_panel.focused_page().unwrap(), &selected);
                assert_eq!(app.side_panel.pages.len(), 2);
                assert!(!app.side_panel_user_hidden);
                app.input = "/side on".to_string();
                app.submit_input();
                assert!(!app.side_panel_fullscreen, "on must be idempotent");
            }
        }
    });
}

#[test]
fn test_side_panel_app_refresh_stays_closed_and_reopens_current_selection() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        for (command, page_id) in [
            ("/splitview on", "split_view"),
            ("/observe on", "observe"),
            ("/todos on", "session_todos"),
        ] {
            app.input = command.to_string();
            app.submit_input();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            app.dismiss_side_panel();
            app.push_display_message(DisplayMessage::assistant("new live content"));
            app.refresh_split_view_if_needed();
            app.observe_tool_call(&crate::message::ToolCall {
                id: "side-refresh".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "AGENTS.md"}),
                intent: None,
                thought_signature: None,
            });
            app.refresh_todos_view_if_needed();
            assert!(
                app.side_panel.focused_page().is_none(),
                "refresh reopened {page_id}"
            );
            assert_eq!(app.last_side_panel_focus_id.as_deref(), Some(page_id));
            app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
                .unwrap();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            app.dismiss_side_panel();
            app.input = command.to_string();
            app.submit_input();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            assert!(
                !app.side_panel_user_hidden,
                "explicit app command should reveal"
            );
        }
    });
}

#[test]
fn test_remote_side_command_reopens_after_keyboard_close() {
    let mut app = create_test_app();
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    for _ in 0..3 {
        for _ in 0..2 {
            rt.block_on(app.handle_remote_key(KeyCode::Char('m'), KeyModifiers::ALT, &mut remote))
                .unwrap();
        }
        assert!(app.side_panel.focused_page().is_none());
        app.input = "/side".to_string();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .unwrap();
        assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
        assert!(!app.side_panel_fullscreen);
    }
}

#[test]
fn test_side_panel_button_close_stays_closed_after_split_view_refresh() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.input = "/splitview on".to_string();
    app.submit_input();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 16)).unwrap();
    for _ in 0..3 {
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
        app.push_display_message(DisplayMessage::assistant("new content while closed"));
        app.refresh_split_view_if_needed();
        assert!(app.side_panel.focused_page().is_none());
        render_and_snap(&app, &mut terminal);
        assert!(
            crate::tui::ui::last_layout_snapshot()
                .unwrap()
                .diff_pane_area
                .is_none()
        );
        app.input = "/side".to_string();
        app.submit_input();
        assert_eq!(
            app.side_panel.focused_page_id.as_deref(),
            Some("split_view")
        );
        assert!(
            app.side_panel
                .focused_page()
                .unwrap()
                .content
                .contains("new content while closed")
        );
    }
}

#[test]
fn test_drag_release_over_side_panel_close_does_not_hide_page() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.side_panel = test_side_panel_snapshot("plan", "Plan");

    let backend = ratatui::backend::TestBackend::new(80, 16);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    render_and_snap(&app, &mut terminal);
    let _pane = crate::tui::ui::last_layout_snapshot()
        .unwrap()
        .diff_pane_area
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
}

#[test]
fn test_side_panel_dismiss_survives_local_page_refresh() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        for (command, page_id) in [
            ("/splitview on", "split_view"),
            ("/observe on", "observe"),
            ("/todos on", "session_todos"),
        ] {
            app.input = command.to_string();
            app.submit_input();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            app.dismiss_side_panel();
            app.push_display_message(DisplayMessage::assistant("new live content"));
            app.refresh_split_view_if_needed();
            app.observe_tool_call(&crate::message::ToolCall {
                id: "side-refresh".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "AGENTS.md"}),
                intent: None,
                thought_signature: None,
            });
            app.refresh_todos_view_if_needed();
            assert!(
                app.side_panel.focused_page().is_none(),
                "refresh reopened {page_id}"
            );
            assert_eq!(app.last_side_panel_focus_id.as_deref(), Some(page_id));
            app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
                .unwrap();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            app.dismiss_side_panel();
            app.input = command.to_string();
            app.submit_input();
            assert_eq!(app.side_panel.focused_page_id.as_deref(), Some(page_id));
            assert!(
                !app.side_panel_user_hidden,
                "explicit app command should reveal"
            );
        }
    });
}
