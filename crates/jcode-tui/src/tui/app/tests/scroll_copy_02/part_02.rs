// Purpose: Check composer clicks, badge progress and inline image preferences and supply an edit fixture.
// Invariants: Map wrapped input to the correct cursor position and reuse image signatures only for equivalent image content.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/badge_partial_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_zoom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/markdown_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/ui_prefs.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// └── crates/jcode-tui/tests/test_lock_order.rs
#[test]
fn test_copy_badge_requires_prior_combo_progress() {
    let mut state = CopyBadgeUiState::default();
    let now = std::time::Instant::now();

    state.shift_active = true;
    state.shift_pulse_until = Some(now + std::time::Duration::from_millis(100));
    state.key_active = Some(('s', now + std::time::Duration::from_millis(100)));

    assert!(
        !state.shift_is_active(now),
        "shift should not light before alt"
    );
    assert!(
        !state.key_is_active('s', now),
        "final key should not light before alt+shift"
    );

    state.alt_active = true;
    assert!(
        state.shift_is_active(now),
        "shift should light once alt is active"
    );
    assert!(
        state.key_is_active('s', now),
        "final key should light once alt+shift are active"
    );
}

#[test]
fn test_alt_shift_i_toggles_inline_images_and_persists() {
    // App setup also takes the render lock, so always acquire env first.
    let _env_guard = crate::storage::lock_test_env();
    let _render_lock = scroll_render_test_lock();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let (mut app, _terminal) = create_copy_test_app();
    app.is_remote = true;
    app.remote_side_pane_images
        .push(crate::session::RenderedImage {
            history_message_index: None,
            media_type: "image/png".to_string(),
            data: "image-data".to_string(),
            label: Some("preview.png".to_string()),
            source: crate::session::RenderedImageSource::UserInput,
            anchor: None,
        });
    app.invalidate_side_pane_images_signature();
    assert!(app.inline_images_visible);

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('I'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));
    assert!(!app.inline_images_visible, "Alt+Shift+I should hide images");
    // The notice renders the platform chord via alt_chord (Option symbol on
    // macOS, Alt elsewhere), so assert that instead of a hardcoded "Alt+...".
    assert_eq!(
        app.status_notice(),
        Some(format!(
            "Inline images: hidden ({} to show)",
            jcode_tui_core::keybind::alt_chord("Shift+I")
        ))
    );

    // The flag persists for the next app (e.g. resume after restart).
    assert!(!crate::tui::app::ui_prefs::inline_images_visible());

    app.handle_key_event(KeyEvent::new(
        KeyCode::Char('I'),
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ));
    assert!(
        app.inline_images_visible,
        "second toggle should show images"
    );
    assert!(crate::tui::app::ui_prefs::inline_images_visible());

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn text_only_transcript_updates_keep_inline_image_signature_cached() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, _terminal) = create_copy_test_app();
    app.is_remote = true;
    app.remote_side_pane_images = (0..24)
        .map(|index| crate::session::RenderedImage {
            history_message_index: None,
            media_type: "image/png".to_string(),
            // Large enough to make accidental payload cloning/re-rendering costly,
            // without bloating the test process excessively.
            data: format!("{index:02}-{}", "A".repeat(256 * 1024)),
            label: Some(format!("image-{index}.png")),
            source: crate::session::RenderedImageSource::UserInput,
            anchor: None,
        })
        .collect();
    app.invalidate_side_pane_images_signature();

    let signature = crate::tui::TuiState::side_pane_images_signature(&app);
    assert_eq!(signature.0, 24);
    assert_eq!(app.side_pane_images_signature_cache.get(), Some(signature));

    // Text/tool messages can change many times during a turn. They must not
    // evict the image signature and force all base64 payloads to be cloned and
    // walked again on the next frame.
    app.bump_display_messages_version_no_stats();
    assert_eq!(app.side_pane_images_signature_cache.get(), Some(signature));
    assert_eq!(
        crate::tui::TuiState::side_pane_images_signature(&app),
        signature
    );
}

#[test]
fn inline_image_signature_distinguishes_labels_and_same_prefix_payloads() {
    use std::hash::Hasher as _;

    let signature = |image: &crate::session::RenderedImage| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        crate::tui::hash_rendered_image_signature_fields(image, &mut hasher);
        hasher.finish()
    };
    let base = crate::session::RenderedImage {
        history_message_index: None,
        media_type: "image/png".to_string(),
        data: format!("{}tail-a", "A".repeat(128)),
        label: Some("first.png".to_string()),
        source: crate::session::RenderedImageSource::UserInput,
        anchor: None,
    };
    let mut changed_tail = base.clone();
    changed_tail.data = format!("{}tail-b", "A".repeat(128));
    let mut changed_label = base.clone();
    changed_label.label = Some("second.png".to_string());
    let middle_base = crate::session::RenderedImage {
        data: format!("{}middle-a{}", "A".repeat(128), "Z".repeat(128)),
        ..base.clone()
    };
    let middle_changed = crate::session::RenderedImage {
        data: format!("{}middle-b{}", "A".repeat(128), "Z".repeat(128)),
        ..middle_base.clone()
    };

    assert_ne!(signature(&base), signature(&changed_tail));
    assert_ne!(signature(&base), signature(&changed_label));
    assert_ne!(signature(&middle_base), signature(&middle_changed));
}

fn make_edit_badge_test_app(
    old_line_count: usize,
) -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    let old_string = (0..old_line_count)
        .map(|idx| format!("old line {idx}\n"))
        .collect::<String>();
    let new_string = (0..old_line_count)
        .map(|idx| format!("new line {idx}\n"))
        .collect::<String>();
    app.display_messages = vec![
        DisplayMessage::user("please edit demo.txt"),
        DisplayMessage::tool(
            "Edited demo.txt".to_string(),
            crate::message::ToolCall {
                id: "edit_1".to_string(),
                name: "edit".to_string(),
                input: serde_json::json!({
                    "file_path": "demo.txt",
                    "old_string": old_string,
                    "new_string": new_string,
                }),
                intent: None,
                thought_signature: None,
            },
        ),
    ];
    app.bump_display_messages_version();
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    // Tall enough that a fully expanded 20-line diff still fits *below* the
    // header. The header grew when unconfigured providers became dim rows
    // (8101d1077), and at 40 rows the expanded tail scrolled out of view, so the
    // test failed while the feature under test worked correctly. Size the
    // viewport from the content instead of hardcoding a height that silently
    // depends on header layout.
    let backend = ratatui::backend::TestBackend::new(120, 80);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

#[test]
fn test_mouse_click_in_input_moves_cursor_to_clicked_position() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    // A persisted first-run state can otherwise replace the composer with the
    // suggestion welcome screen, leaving a zero-height input hit target.
    app.push_display_message(DisplayMessage::assistant("seed transcript"));
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.input = "hello world".to_string();
    app.cursor_pos = app.input.len();
    app.set_centered(false);
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(60, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let input_area = layout.input_area.expect("input area");
    let next_prompt = crate::tui::ui::input_ui::next_input_prompt_number(&app);
    let prompt_len = crate::tui::ui::input_ui::input_prompt_len(&app, next_prompt) as u16;

    let handled = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: input_area.x + prompt_len + 2,
        row: input_area.y,
        modifiers: KeyModifiers::empty(),
    });

    assert!(!handled, "clicks should request an immediate redraw");
    assert_eq!(app.cursor_pos, 2);
}

#[test]
fn test_mouse_click_in_main_chat_switches_focus_from_side_panel() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.diff_pane_focus = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: String::new(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "hello".to_string(),
            updated_at_ms: 1,
        }],
    };

    let backend = ratatui::backend::TestBackend::new(80, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let messages_area = layout.messages_area;

    let handled = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: messages_area.x + messages_area.width / 2,
        row: messages_area.y + messages_area.height / 2,
        modifiers: KeyModifiers::empty(),
    });

    assert!(!handled, "clicks should request an immediate redraw");
    assert!(
        !app.diff_pane_focus,
        "clicking chat should restore chat focus"
    );
    assert_eq!(app.status_notice(), Some("Focus: chat".to_string()));
}

#[test]
fn test_mouse_click_in_input_switches_focus_from_side_panel() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    // Keep first-run suggestions from replacing the composer under test.
    app.push_display_message(DisplayMessage::assistant("seed transcript"));
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.diff_pane_focus = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: String::new(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "hello".to_string(),
            updated_at_ms: 1,
        }],
    };
    app.input = "hello world".to_string();
    app.cursor_pos = app.input.len();
    app.set_centered(false);
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(60, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let input_area = layout.input_area.expect("input area");
    let next_prompt = crate::tui::ui::input_ui::next_input_prompt_number(&app);
    let prompt_len = crate::tui::ui::input_ui::input_prompt_len(&app, next_prompt) as u16;

    let handled = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: input_area.x + prompt_len + 2,
        row: input_area.y,
        modifiers: KeyModifiers::empty(),
    });

    assert!(!handled, "clicks should request an immediate redraw");
    assert_eq!(app.cursor_pos, 2);
    assert!(
        !app.diff_pane_focus,
        "clicking input should restore chat focus"
    );
    assert_eq!(app.status_notice(), Some("Focus: chat".to_string()));
}

#[test]
fn test_mouse_click_in_wrapped_input_moves_cursor_to_second_visual_line() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    // Keep first-run suggestions from replacing the composer under test.
    app.push_display_message(DisplayMessage::assistant("seed transcript"));
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.input = "abcdefghij".to_string();
    app.cursor_pos = 0;
    app.set_centered(false);
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(11, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let input_area = layout.input_area.expect("input area");

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: input_area.x + 4,
        row: input_area.y + 1,
        modifiers: KeyModifiers::empty(),
    });

    // The idle composer no longer reserves space for the old send-mode glyph,
    // so this 11-column input wraps after eight characters. Column four on the
    // second visual line is one character into that segment.
    assert_eq!(app.cursor_pos, 9);
}

/// Ctrl+wheel (how terminals report a trackpad pinch) over an inline image
/// steps its size without wrapping, while Ctrl+wheel elsewhere still scrolls.
#[path = "part_02/image_zoom.rs"]
mod image_zoom;

include!("math_selection.rs");

include!("badge_partial_selection.rs");

#[path = "part_02_additional_tests.rs"]
mod additional_test_copy_badge_modifier_highlights_while_held;

#[path = "part_02/edit_expansion.rs"]
mod edit_expansion;
#[path = "part_02/image_clicks.rs"]
mod image_clicks;
#[path = "part_02/image_draw.rs"]
mod image_draw;
#[path = "part_02/markdown_clicks.rs"]
mod markdown_clicks;
#[path = "part_02/panel_close.rs"]
mod panel_close;
#[path = "part_02/panel_diff_focus.rs"]
mod panel_diff_focus;
