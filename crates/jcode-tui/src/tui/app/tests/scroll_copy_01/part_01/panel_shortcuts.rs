// Purpose: Route translated symbols, pane shortcuts and prompt jumps through local and remote handlers.
// Invariants: Respect hidden panels, separate diagram visibility from images and preserve the macOS fallback.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_shift_slash_preserves_layout_translated_slash() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(app.handle_remote_key(KeyCode::Char('/'), KeyModifiers::SHIFT, &mut remote))
        .unwrap();

    assert_eq!(app.input(), "/");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_remote_key_event_shift_slash_preserves_layout_translated_slash() {
    use crossterm::event::{KeyEvent, KeyEventKind};

    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(remote::handle_remote_key_event(
        &mut app,
        KeyEvent::new_with_kind(KeyCode::Char('/'), KeyModifiers::SHIFT, KeyEventKind::Press),
        &mut remote,
    ))
    .unwrap();

    assert_eq!(app.input(), "/");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_remote_control_alt_symbol_inserts_layout_translated_text() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(app.handle_remote_key(
        KeyCode::Char('@'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
        &mut remote,
    ))
    .unwrap();

    assert_eq!(app.input(), "@");
    assert_eq!(app.cursor_pos(), 1);
}

#[test]
fn test_local_alt_m_cycles_side_panel_split_fullscreen_hidden() {
    let mut app = create_test_app();
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.last_side_panel_focus_id = Some("plan".to_string());

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert!(app.side_panel_fullscreen);
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert_eq!(
        app.status_notice(),
        Some("Side panel: Plan (fullscreen)".to_string())
    );

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert!(!app.side_panel_fullscreen);
    assert_eq!(app.side_panel.focused_page_id, None);
    assert_eq!(
        app.status_notice(),
        Some(crate::tui::ui::SIDE_PANEL_DISMISSED_HINT.to_string())
    );

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert_eq!(app.status_notice(), Some("Side panel: Plan".to_string()));
}

#[test]
fn test_local_alt_m_hidden_side_panel_stays_hidden_across_snapshot_update() {
    let mut app = create_test_app();
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.last_side_panel_focus_id = Some("plan".to_string());

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id, None);

    app.set_side_panel_snapshot(test_side_panel_snapshot("plan", "Updated plan"));
    assert_eq!(app.side_panel.focused_page_id, None);
    assert_eq!(app.side_panel.pages[0].title, "Updated plan");

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert_eq!(
        app.status_notice(),
        Some("Side panel: Updated plan".to_string())
    );
}

#[test]
fn test_local_alt_m_does_not_toggle_diagram_pane_when_side_panel_is_empty() {
    let mut app = create_test_app();
    app.side_panel = crate::side_panel::SidePanelSnapshot::default();
    app.diagram_pane_enabled = true;

    app.handle_key(KeyCode::Char('m'), KeyModifiers::ALT)
        .unwrap();

    assert!(app.diagram_pane_enabled);
    assert!(
        app.status_notice()
            .is_some_and(|notice| notice.starts_with("Side panel: no pages")),
        "notice: {:?}",
        app.status_notice()
    );
}

#[test]
fn test_local_alt_shift_m_toggles_diagram_pane() {
    let mut app = create_test_app();
    app.side_panel = crate::side_panel::SidePanelSnapshot::default();
    app.diagram_pane_enabled = true;

    app.handle_key(KeyCode::Char('M'), KeyModifiers::ALT | KeyModifiers::SHIFT)
        .unwrap();
    assert!(!app.diagram_pane_enabled);
    assert_eq!(app.status_notice(), Some("Diagram pane: OFF".to_string()));

    // Legacy terminals send uppercase with only ALT.
    app.handle_key(KeyCode::Char('M'), KeyModifiers::ALT)
        .unwrap();
    assert!(app.diagram_pane_enabled);
    assert_eq!(app.status_notice(), Some("Diagram pane: ON".to_string()));
}

#[test]
fn test_images_do_not_drive_side_panel_visibility() {
    // Images now render inline in the transcript flow, so they must not flip the
    // side panel on, arm an auto-hide timer, or otherwise behave like the old
    // pinned-image side pane.
    let mut app = create_test_app();
    app.is_remote = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot::default();
    app.remote_side_pane_images
        .push(crate::session::RenderedImage {
            history_message_index: None,
            media_type: "image/png".to_string(),
            data: "image-data".to_string(),
            label: Some("preview.png".to_string()),
            source: crate::session::RenderedImageSource::UserInput,
            anchor: None,
        });

    // Auto-hide bookkeeping is now a no-op for images.
    assert!(!app.update_pinned_images_auto_hide());
    assert!(app.pinned_images_auto_hide_deadline.is_none());
    assert!(!app.side_panel_user_hidden);
}

#[test]
fn test_remote_alt_m_cycles_side_panel_split_fullscreen_hidden() {
    let mut app = create_test_app();
    app.side_panel = test_side_panel_snapshot("plan", "Plan");
    app.last_side_panel_focus_id = Some("plan".to_string());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(app.handle_remote_key(KeyCode::Char('m'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    assert!(app.side_panel_fullscreen);
    assert_eq!(
        app.status_notice(),
        Some("Side panel: Plan (fullscreen)".to_string())
    );

    rt.block_on(app.handle_remote_key(KeyCode::Char('m'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id, None);
    assert_eq!(
        app.status_notice(),
        Some(crate::tui::ui::SIDE_PANEL_DISMISSED_HINT.to_string())
    );

    rt.block_on(app.handle_remote_key(KeyCode::Char('m'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert_eq!(app.status_notice(), Some("Side panel: Plan".to_string()));
}

#[test]
fn test_remote_alt_y_toggles_copy_selection_instead_of_typing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(app.handle_remote_key(KeyCode::Char('y'), KeyModifiers::ALT, &mut remote))
        .unwrap();

    assert!(app.copy_selection_mode);
    assert!(app.input.is_empty(), "Alt+Y must not insert text");
}

#[test]
fn test_remote_alt_i_toggles_info_widget_instead_of_typing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let initially_enabled = crate::tui::info_widget::is_enabled();

    rt.block_on(app.handle_remote_key(KeyCode::Char('i'), KeyModifiers::ALT, &mut remote))
        .unwrap();

    assert_ne!(crate::tui::info_widget::is_enabled(), initially_enabled);
    assert!(app.input.is_empty(), "Alt+I must not insert text");
    crate::tui::info_widget::toggle_enabled();
}

#[test]
fn test_prompt_jump_ctrl_brackets() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 20);

    // Seed max scroll estimates before key handling.
    render_and_snap(&app, &mut terminal);

    assert_eq!(app.scroll_offset, 0);
    assert!(!app.auto_scroll_paused);

    app.handle_key(KeyCode::Char('['), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.auto_scroll_paused);
    assert!(app.scroll_offset > 0);

    let after_up = app.scroll_offset;
    app.handle_key(KeyCode::Char(']'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.scroll_offset <= after_up);
}

// NOTE: test_prompt_jump_ctrl_digits_by_recency was removed because it relied on
// pre-render prompt positions that no longer exist. The render-based version
// test_prompt_jump_ctrl_digit_is_recency_rank_in_app covers this functionality.

#[cfg(target_os = "macos")]
#[test]
fn test_prompt_jump_ctrl_esc_fallback_on_macos() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 20);

    render_and_snap(&app, &mut terminal);

    assert_eq!(app.scroll_offset, 0);
    app.handle_key(KeyCode::Esc, KeyModifiers::CONTROL).unwrap();
    assert!(app.auto_scroll_paused);
    assert!(app.scroll_offset > 0);
}

#[test]
fn test_ctrl_digit_side_panel_preset_in_app() {
    let mut app = create_test_app();

    app.handle_key(KeyCode::Char('1'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.diagram_pane_ratio_target, 25);

    app.handle_key(KeyCode::Char('2'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.diagram_pane_ratio_target, 50);

    app.handle_key(KeyCode::Char('3'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.diagram_pane_ratio_target, 75);

    app.handle_key(KeyCode::Char('4'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.diagram_pane_ratio_target, 100);
}
