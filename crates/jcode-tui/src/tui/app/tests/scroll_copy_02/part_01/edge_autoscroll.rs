// Purpose: Advance chat selection while dragging at or near the top edge.
// Invariants: Scroll by one row per tick and stop when the button is released.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;

#[test]
fn test_copy_selection_drag_to_top_edge_auto_scrolls_chat() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    // Tall transcript so there is more content above the viewport to scroll into.
    let lines = (1..=200)
        .map(|idx| format!("line {idx:03}"))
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
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;

    let backend = ratatui::backend::TestBackend::new(60, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    app.handle_key(KeyCode::Char('y'), KeyModifiers::ALT)
        .unwrap();

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let area = layout.messages_area;
    let top_row = area.y;
    let lower_row = area.y + area.height / 2;
    let col = area.x + 1;

    // Anchor in the middle of the viewport.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row: lower_row,
        modifiers: KeyModifiers::empty(),
    });

    let before = app.scroll_offset();
    // Dragging to the top boundary row should pull more transcript into view,
    // just like selecting past the top edge of a browser window.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: col,
        row: top_row,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        app.scroll_offset() < before,
        "drag to top edge should auto-scroll chat up (before={before}, after={})",
        app.scroll_offset()
    );

    // Browser-style continuous scroll: holding the drag at the edge keeps pulling
    // in more transcript on subsequent ticks without any further mouse movement.
    let after_drag = app.scroll_offset();
    assert!(app.progress_copy_selection_edge_autoscroll());
    assert!(
        app.scroll_offset() < after_drag,
        "edge autoscroll tick should keep scrolling (after_drag={after_drag}, after_tick={})",
        app.scroll_offset()
    );

    // The redraw loop must stay responsive while the mouse is held at the edge,
    // even though the transcript is otherwise idle and no further mouse events
    // arrive. Otherwise the deep-idle 5s cadence would stall the autoscroll.
    assert!(
        crate::tui::TuiState::copy_selection_edge_autoscroll_active(&app),
        "edge autoscroll should be reported active while drag is held at edge"
    );
    assert!(
        crate::tui::periodic_redraw_required(&app),
        "periodic redraw must be required while edge autoscroll is armed"
    );
    let policy = crate::perf::tui_policy();
    let interval = crate::tui::redraw_interval_with_policy(&app, &policy);
    assert!(
        interval <= crate::tui::REDRAW_IDLE,
        "redraw interval should stay fast during edge autoscroll, got {interval:?}"
    );

    // Simulate the real tick loop driving several frames with the mouse held
    // still (no further drag events): it should keep scrolling toward the top.
    let mut prev = app.scroll_offset();
    for _ in 0..5 {
        if prev == 0 {
            break;
        }
        assert!(app.progress_copy_selection_edge_autoscroll());
        assert!(
            app.scroll_offset() < prev,
            "held-still tick should keep scrolling up (prev={prev}, now={})",
            app.scroll_offset()
        );
        prev = app.scroll_offset();
    }

    // Releasing the mouse stops the continuous autoscroll.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: col,
        row: top_row,
        modifiers: KeyModifiers::empty(),
    });
    assert!(!app.progress_copy_selection_edge_autoscroll());
    assert!(!crate::tui::TuiState::copy_selection_edge_autoscroll_active(&app));
}

#[test]
fn test_edge_autoscroll_is_one_line_per_tick_and_stops_on_release() {
    // Regression for issue #1332: the drag-edge autoscroll used to be driven
    // through the mouse-wheel momentum path. Every tick looked like a hard
    // flick, so the queue saturated and the view scrolled ~3 lines/frame
    // (~180 lines/s), then kept gliding after release while the leftover queue
    // drained. It must move exactly one line per tick and stop dead on release.
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    let lines = (1..=200)
        .map(|idx| format!("line {idx:03}"))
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
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;

    let backend = ratatui::backend::TestBackend::new(60, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    app.handle_key(KeyCode::Char('y'), KeyModifiers::ALT)
        .unwrap();

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let area = layout.messages_area;
    let col = area.x + 1;

    // Anchor mid-viewport, then drag onto the top boundary row.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row: area.y + area.height / 2,
        modifiers: KeyModifiers::empty(),
    });
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: col,
        row: area.y,
        modifiers: KeyModifiers::empty(),
    });

    // The rate must follow the tick cadence, not the display refresh rate.
    let interval = crate::tui::redraw_interval_with_policy(&app, &crate::perf::tui_policy());
    assert_eq!(
        interval,
        crate::tui::redraw_schedule::REDRAW_COPY_AUTOSCROLL,
        "drag-edge autoscroll must pin the tick to its own cadence"
    );

    // Held-still ticks move exactly one line each: never a velocity-scaled
    // wheel notch (~3 lines/frame before the fix), and never accelerating.
    for tick in 0..5 {
        let before = app.scroll_offset();
        assert!(app.progress_copy_selection_edge_autoscroll());
        assert_eq!(
            before.saturating_sub(app.scroll_offset()),
            1,
            "held tick {tick} must move exactly one line"
        );
    }

    // Release: the autoscroll stops and nothing glides afterwards.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: col,
        row: area.y,
        modifiers: KeyModifiers::empty(),
    });
    assert!(!app.progress_copy_selection_edge_autoscroll());
    let settled = app.scroll_offset();
    for _ in 0..10 {
        assert!(!app.progress_copy_selection_edge_autoscroll());
    }
    assert_eq!(
        app.scroll_offset(),
        settled,
        "the view must not drift after release (no momentum glide)"
    );
}

#[test]
fn test_copy_selection_drag_near_top_edge_keeps_auto_scrolling() {
    // Regression: holding the cursor *near* (not exactly on) the top boundary
    // row used to fall outside the edge trigger, which disarmed the continuous
    // autoscroll. The drag then only nudged one step per mouse movement and
    // stalled entirely while the cursor was held still. A small browser-style
    // "hot zone" band near each edge keeps the autoscroll armed so the
    // transcript keeps scrolling while the mouse is held anywhere near the edge.
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    let lines = (1..=200)
        .map(|idx| format!("line {idx:03}"))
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
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;

    let backend = ratatui::backend::TestBackend::new(60, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);

    app.handle_key(KeyCode::Char('y'), KeyModifiers::ALT)
        .unwrap();

    let layout = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let area = layout.messages_area;
    let lower_row = area.y + area.height / 2;
    let col = area.x + 1;
    // One row *inside* the top boundary: this is the spot that used to fail.
    let near_top_row = area.y + 1;
    assert!(
        near_top_row > area.y,
        "test must drag strictly inside the top boundary row"
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row: lower_row,
        modifiers: KeyModifiers::empty(),
    });

    let before = app.scroll_offset();
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: col,
        row: near_top_row,
        modifiers: KeyModifiers::empty(),
    });
    assert!(
        app.scroll_offset() < before,
        "drag near (not on) the top edge should auto-scroll up (before={before}, after={})",
        app.scroll_offset()
    );

    // The autoscroll must stay armed so holding the cursor still keeps pulling in
    // more transcript on subsequent ticks (the original bug stalled here).
    assert!(
        crate::tui::TuiState::copy_selection_edge_autoscroll_active(&app),
        "holding near the top edge should keep the continuous autoscroll armed"
    );

    let mut prev = app.scroll_offset();
    for _ in 0..5 {
        if prev == 0 {
            break;
        }
        assert!(app.progress_copy_selection_edge_autoscroll());
        assert!(
            app.scroll_offset() < prev,
            "held-still tick near the edge should keep scrolling up (prev={prev}, now={})",
            app.scroll_offset()
        );
        prev = app.scroll_offset();
    }

    // Releasing the mouse stops the continuous autoscroll.
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: col,
        row: near_top_row,
        modifiers: KeyModifiers::empty(),
    });
    assert!(!crate::tui::TuiState::copy_selection_edge_autoscroll_active(&app));
}
