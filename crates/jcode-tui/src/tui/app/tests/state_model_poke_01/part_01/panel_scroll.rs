// Purpose: Refresh a page and route wheel input over tool and diff panes.
// Invariants: Preserve same-page scroll position, keyboard focus and the expected wheel sensitivity.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;

#[test]
fn test_goal_side_panel_focus_updates_status_notice() {
    let mut app = create_test_app();

    app.set_side_panel_snapshot(crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("goals".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "goals".to_string(),
            title: "Goals".to_string(),
            file_path: "".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "# Goals".to_string(),
            updated_at_ms: 1,
        }],
    });
    assert_eq!(app.status_notice(), Some("Goals".to_string()));

    app.set_side_panel_snapshot(crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("goal.ship-mobile-mvp".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "goal.ship-mobile-mvp".to_string(),
            title: "Goal: Ship mobile MVP".to_string(),
            file_path: "".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "# Goal: Ship mobile MVP".to_string(),
            updated_at_ms: 2,
        }],
    });
    assert_eq!(
        app.status_notice(),
        Some("Goal: Ship mobile MVP".to_string())
    );
}

#[test]
fn test_side_panel_same_page_update_preserves_scroll_position() {
    let mut app = create_test_app();
    app.diff_pane_scroll = 14;
    app.diff_pane_scroll_x = 3;

    let first = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: "plan.md".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "# Plan\n\nVersion 1".to_string(),
            updated_at_ms: 1,
        }],
    };
    app.set_side_panel_snapshot(first);
    app.diff_pane_scroll = 14;
    app.diff_pane_scroll_x = 3;

    let second = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: "plan.md".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "# Plan\n\nVersion 2".to_string(),
            updated_at_ms: 2,
        }],
    };
    app.set_side_panel_snapshot(second);

    assert_eq!(app.diff_pane_scroll, 14);
    assert_eq!(app.diff_pane_scroll_x, 3);
}

#[test]
fn test_mouse_scroll_over_diff_pane_scrolls_side_panel_without_changing_focus() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _) = make_edit_badge_test_app(30);
    app.diff_mode = crate::config::DiffDisplayMode::File;
    app.diff_pane_scroll = 5;
    app.diff_pane_focus = false;
    app.diff_pane_auto_scroll = true;

    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 40, 20),
        None,
        Some(Rect::new(40, 0, 20, 20)),
        None,
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 45,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert_eq!(app.diff_pane_scroll, 8);
    assert!(!app.diff_pane_focus);
    assert!(!app.diff_pane_auto_scroll);
}

#[test]
fn test_mouse_scroll_animation_preserves_side_pane_scroll_sensitivity() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _) = make_edit_badge_test_app(30);
    app.diff_mode = crate::config::DiffDisplayMode::File;
    app.diff_pane_scroll = 5;
    app.diff_pane_auto_scroll = true;

    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 40, 20),
        None,
        Some(Rect::new(40, 0, 20, 20)),
        None,
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 45,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert_eq!(
        app.diff_pane_scroll, 8,
        "one wheel notch should drain the full side-pane scroll amount"
    );

    let _ = crate::tui::app::local::handle_tick(&mut app);
    assert_eq!(app.diff_pane_scroll, 8);

    crate::tui::app::local::handle_tick(&mut app);
    assert_eq!(
        app.diff_pane_scroll, 8,
        "ticks should not add extra scroll after the wheel notch drained"
    );
}

#[test]
fn test_mouse_scroll_over_tool_side_panel_scrolls_shared_right_pane_without_changing_focus() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.diff_pane_scroll = 5;
    app.diff_pane_focus = false;
    app.diff_pane_auto_scroll = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: "".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "hello".to_string(),
            updated_at_ms: 1,
        }],
    };

    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 40, 20),
        None,
        Some(Rect::new(40, 0, 20, 20)),
        None,
    );

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 45,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        !scroll_only,
        "side-panel wheel scroll should request an immediate redraw"
    );
    assert_eq!(app.diff_pane_scroll, 8);
    assert!(!app.diff_pane_focus);
    assert!(!app.diff_pane_auto_scroll);
}
