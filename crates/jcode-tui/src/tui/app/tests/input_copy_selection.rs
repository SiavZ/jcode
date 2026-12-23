// Purpose: Exercise long transcripts, offscreen renders and drag starts outside the composer.
// Invariants: Keep live copy geometry stable beyond u16 line counts and isolate chat from input text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_copy_pane_drag.rs
// ├── crates/jcode-tui/src/tui/ui_interactive_state.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// └── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// Tests for copy-selection in the prompt composer (input box), issue #430:
// text being typed must be drag-selectable and copyable with the mouse, just
// like the transcript, without ever copying the prompt decoration.

/// Exercise the real draw path, not a hand-installed viewport snapshot. A
/// transcript is a usize-sized document even though the terminal uses u16 cells.
#[test]
fn test_long_transcript_u16_boundaries_keep_repeated_copy_working() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let mut app = create_test_app();
    crate::tui::info_widget::set_dock_disabled_for_test(true);
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.input = "composer still copies".to_string();
    app.cursor_pos = app.input.len();
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).expect("test terminal");

    // Measure the frame's header/spacer overhead once so these are actual
    // wrapped-line boundaries, rather than approximately 65K source lines.
    app.display_messages = vec![DisplayMessage::assistant(format!(
        "```text\n{}```",
        "copy boundary\n".repeat(8)
    ))];
    app.bump_display_messages_version();
    render_and_snap(&app, &mut terminal);
    let overhead = crate::tui::ui::copy_viewport_line_count().expect("chat snapshot") - 8;

    for target in [65_534usize, 65_535, 65_536, 65_537] {
        app.display_messages = vec![DisplayMessage::assistant(format!(
            "```text\n{}```",
            "copy boundary\n".repeat(target - overhead)
        ))];
        app.bump_display_messages_version();
        // Both enabled hysteresis branches and the disabled-scrollbar path
        // must finish drawing and publish copy geometry on consecutive frames.
        for scrollbar in [false, true, true, false] {
            app.chat_native_scrollbar = scrollbar;
            render_and_snap(&app, &mut terminal);
            assert_eq!(crate::tui::ui::copy_viewport_line_count(), Some(target));
            assert_eq!(
                crate::tui::ui::interactive_state::chat_scrollbar_visible_for_tests(),
                scrollbar
            );
            assert!(
                crate::tui::ui::copy_viewport_visible_range()
                    .is_some_and(|(start, end)| start < end && end <= target)
            );

            for key in [KeyCode::Enter, KeyCode::Char('y')] {
                app.enter_copy_selection_mode();
                assert!(app.select_chat_viewport_context());
                let expected = app
                    .current_copy_selection_text()
                    .expect("visible selection");
                assert!(expected.contains("copy boundary"));
                assert!(app.handle_copy_selection_key(key, KeyModifiers::empty()));
                assert_eq!(clipboard.text().as_deref(), Some(expected.as_str()));
                assert!(!app.copy_selection_mode);
                assert!(app.copy_selection_anchor.is_none());
            }

            // Mouse release must keep working after keyboard mode has cleared
            // its selection, including composer geometry late in a long session.
            let points = input_pane_screen_points(80, 24);
            let start = points
                .iter()
                .find(|(_, _, p)| p.column == 0)
                .expect("input start");
            let end = points
                .iter()
                .max_by_key(|(_, _, p)| p.column)
                .expect("input end");
            assert_eq!(
                drag_copy(&mut app, (start.0, start.1), (end.0, end.1)),
                app.input
            );
            assert!(!app.copy_selection_dragging);
            assert!(app.copy_selection_pending_anchor.is_none());
        }
    }
}

#[test]
fn test_offscreen_benchmark_preserves_live_copy_geometry_without_redraw() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.input = "live composer".to_string();
    app.cursor_pos = app.input.len();
    app.display_messages = vec![DisplayMessage::assistant("live transcript\n".repeat(80))];
    app.bump_display_messages_version();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    render_and_snap(&app, &mut terminal);
    let layout = format!("{:?}", crate::tui::ui::last_layout_snapshot());
    let frame = crate::tui::ui::last_chat_frame().unwrap();
    let lines = crate::tui::ui::copy_viewport_line_count();
    let scroll = (
        crate::tui::ui::last_max_scroll(),
        crate::tui::ui::last_total_wrapped_lines(),
    );
    let points = input_pane_screen_points(80, 24);
    let start = points.iter().find(|(_, _, p)| p.column == 0).unwrap();
    let end = points.iter().max_by_key(|(_, _, p)| p.column).unwrap();

    let result = app.handle_debug_command(
        r#"side-panel-latency:{"iterations":8,"warmup_iterations":2,"include_samples":false}"#,
    );
    let value: serde_json::Value =
        serde_json::from_str(&result).unwrap_or_else(|e| panic!("benchmark JSON: {e}: {result}"));
    assert_eq!(value["ok"], true);
    // No live draw here: queued input must still use the original terminal.
    assert_eq!(
        format!("{:?}", crate::tui::ui::last_layout_snapshot()),
        layout
    );
    assert!(std::sync::Arc::ptr_eq(
        &frame,
        &crate::tui::ui::last_chat_frame().unwrap()
    ));
    assert_eq!(crate::tui::ui::copy_viewport_line_count(), lines);
    assert_eq!(
        (
            crate::tui::ui::last_max_scroll(),
            crate::tui::ui::last_total_wrapped_lines()
        ),
        scroll
    );
    assert_eq!(
        drag_copy(&mut app, (start.0, start.1), (end.0, end.1)),
        "live composer"
    );

    let recovered = std::panic::catch_unwind(|| {
        let _saved = crate::tui::ui::interactive_state::preserve_interactive_render_state();
        crate::tui::ui::clear_copy_viewport_snapshot();
        panic!("offscreen diagnostic failed");
    });
    assert!(recovered.is_err());
    assert_eq!(crate::tui::ui::copy_viewport_line_count(), lines);
    assert_eq!(
        crate::tui::ui::input_pane_line_text(0).as_deref(),
        Some("live composer")
    );
}

/// Scan the rendered frame for screen cells that hit-test into the composer
/// (`Input`) pane, returning `(col, row, point)` triples.
fn input_pane_screen_points(
    width: u16,
    height: u16,
) -> Vec<(u16, u16, crate::tui::CopySelectionPoint)> {
    let mut points = Vec::new();
    for row in 0..height {
        for col in 0..width {
            if let Some(point) = crate::tui::ui::copy_point_from_screen(col, row)
                && point.pane == crate::tui::CopySelectionPane::Input
            {
                points.push((col, row, point));
            }
        }
    }
    points
}

fn drag_copy(app: &mut App, start: (u16, u16), end: (u16, u16)) -> String {
    let copied = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let copied_for_closure = copied.clone();
    app.handle_copy_selection_mouse_with(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: start.0,
            row: start.1,
            modifiers: KeyModifiers::empty(),
        },
        |_| true,
    );
    app.handle_copy_selection_mouse_with(
        MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: end.0,
            row: end.1,
            modifiers: KeyModifiers::empty(),
        },
        |_| true,
    );
    app.handle_copy_selection_mouse_with(
        MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: end.0,
            row: end.1,
            modifiers: KeyModifiers::empty(),
        },
        |text| {
            *copied_for_closure.lock().unwrap() = text.to_string();
            true
        },
    );

    copied.lock().unwrap().clone()
}

#[test]
fn test_copy_first_drag_outside_composer_still_copies() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.input = "coalesced drag draft".to_string();
    app.cursor_pos = app.input.len();
    app.display_messages = vec![DisplayMessage::assistant("transcript stays separate")];
    app.bump_display_messages_version();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    render_and_snap(&app, &mut terminal);

    let points = input_pane_screen_points(80, 24);
    let start = points.iter().find(|(_, _, p)| p.column == 0).unwrap();
    let end = points.iter().max_by_key(|(_, _, p)| p.column).unwrap();
    let below_input = (
        start.0,
        points.iter().map(|(_, row, _)| *row).max().unwrap() + 1,
    );
    assert!(below_input.1 < 24);
    let chat = (0..24u16)
        .flat_map(|row| (0..80u16).map(move |col| (col, row)))
        .find(|(col, row)| {
            crate::tui::ui::copy_point_from_screen(*col, *row)
                .is_some_and(|p| p.pane == crate::tui::CopySelectionPane::Chat)
        })
        .expect("chat point above the composer");

    // A terminal can coalesce motion so the first drag already lands outside
    // the pressed pane. No intermediate in-pane drag may be assumed.
    for (anchor, target) in [((start.0, start.1), below_input), ((end.0, end.1), chat)] {
        assert_eq!(drag_copy(&mut app, anchor, target), app.input);
        assert_eq!(
            app.current_copy_selection_pane(),
            Some(crate::tui::CopySelectionPane::Input)
        );
        assert!(!app.copy_selection_dragging);
        assert!(app.copy_selection_pending_anchor.is_none());
    }
}

#[test]
fn test_copy_first_drag_outside_chat_with_long_history_still_copies() {
    let _render_lock = scroll_render_test_lock();
    let clipboard = CapturedClipboard::new();
    let mut app = create_test_app();
    app.display_messages = (0..12_000)
        .map(|index| {
            DisplayMessage::assistant(format!(
                "```text\nhistory marker {index}\n{}\n```",
                "history detail\n".repeat(5)
            ))
        })
        .collect();
    app.bump_display_messages_version();
    app.input = "composer must not leak into chat copy".to_string();
    app.cursor_pos = app.input.len();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    render_and_snap(&app, &mut terminal);
    assert!(crate::tui::ui::copy_viewport_line_count().unwrap() > u16::MAX as usize);

    let start = (0..24u16)
        .flat_map(|row| (0..80u16).map(move |col| (col, row)))
        .find(|(col, row)| {
            crate::tui::ui::copy_point_from_screen(*col, *row).is_some_and(|point| {
                point.pane == crate::tui::CopySelectionPane::Chat
                    && point.abs_line > u16::MAX as usize
                    && crate::tui::ui::copy_viewport_line_text(point.abs_line)
                        .is_some_and(|text| text.contains("history marker 11999"))
            })
        })
        .expect("last message is visible in document coordinates");
    let input_points = input_pane_screen_points(80, 24);
    let target = (input_points[0].0, input_points[0].1);
    let expected = crate::tui::ui::copy_selection_text(crate::tui::CopySelectionRange {
        start: crate::tui::ui::copy_point_from_screen(start.0, start.1).unwrap(),
        end: crate::tui::ui::copy_pane_drag_point(
            crate::tui::CopySelectionPane::Chat,
            target.0,
            target.1,
        )
        .unwrap(),
    })
    .unwrap();

    for (kind, (column, row)) in [
        (MouseEventKind::Down(MouseButton::Left), start),
        (MouseEventKind::Drag(MouseButton::Left), target),
        (MouseEventKind::Up(MouseButton::Left), target),
    ] {
        app.handle_mouse_event(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::empty(),
        });
    }
    assert!(expected.contains("history marker 11999"), "{expected:?}");
    assert!(!expected.contains(&app.input));
    assert_eq!(clipboard.text().as_deref(), Some(expected.as_str()));
    assert_eq!(
        app.current_copy_selection_pane(),
        Some(crate::tui::CopySelectionPane::Chat)
    );
    assert!(!app.copy_selection_dragging);
    assert!(app.copy_selection_pending_anchor.is_none());
}

#[path = "input_copy_selection/composer_autoscroll.rs"]
mod composer_autoscroll;
#[path = "input_copy_selection/composer_drag.rs"]
mod composer_drag;
