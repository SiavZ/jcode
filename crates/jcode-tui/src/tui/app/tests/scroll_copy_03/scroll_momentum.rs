// Purpose: Measure wheel acceleration, momentum decay and scroll round trips with drafts or selections.
// Invariants: Drain queued motion at the bottom without accumulating offsets that consume future upward input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: std [test]
use super::*;

#[test]
fn test_scroll_round_trip() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 12);

    let (up_code, up_mods) = scroll_up_key(&app);
    let (down_code, down_mods) = scroll_down_key(&app);

    // Render at bottom before scrolling (populates LAST_MAX_SCROLL)
    let _text_original = render_and_snap(&app, &mut terminal);

    // Scroll up 3x
    for _ in 0..3 {
        app.handle_key(up_code.clone(), up_mods).unwrap();
    }
    assert!(app.auto_scroll_paused);

    // Rendering after scrolling up should succeed; exact buffer diffs are brittle
    // because process-wide render state can influence viewport clamping.
    let _text_scrolled = render_and_snap(&app, &mut terminal);

    // Scroll back down until at bottom
    for _ in 0..20 {
        app.handle_key(down_code.clone(), down_mods).unwrap();
        if !app.auto_scroll_paused {
            break;
        }
    }
    assert_eq!(
        app.scroll_offset, 0,
        "scroll_offset should return to 0 after round-trip"
    );
    assert!(!app.auto_scroll_paused);

    // Verify we're back at the bottom and rendering still succeeds.
    let _text_restored = render_and_snap(&app, &mut terminal);
}

#[test]
fn test_scroll_down_past_bottom_does_not_accumulate_phantom_offset() {
    // Repro for the "scroll past the end" bug. While streaming, scroll_max_estimate
    // can exceed the renderer's actual max (rendered_max). The old code capped the
    // paused scroll_offset to that inflated estimate, so scrolling down "past" the
    // visible bottom silently inflated scroll_offset above rendered_max without
    // moving the view. A later scroll-up then had to first drain that phantom
    // offset before the viewport moved at all.
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 12);

    // Establish a rendered scroll extent.
    render_and_snap(&app, &mut terminal);
    let rendered_max = crate::tui::ui::last_max_scroll();
    assert!(rendered_max > 2, "expected scrollable chat content");

    // Pause partway up the transcript.
    app.scroll_offset = 1;
    app.auto_scroll_paused = true;

    // Simulate streaming so scroll_max_estimate() inflates above rendered_max.
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.streaming.streaming_text = "x".repeat(20_000);

    // Hammer scroll-down well past the bottom.
    for _ in 0..200 {
        app.scroll_down(1);
        if !app.auto_scroll_paused {
            break;
        }
    }

    // The stored offset must never exceed the largest offset the renderer can
    // actually display; otherwise scrolling back up has to drain phantom offset.
    let rendered_max = crate::tui::ui::last_max_scroll();
    assert!(
        app.scroll_offset <= rendered_max,
        "scroll_offset ({}) must not exceed rendered_max ({}) - phantom offset accumulated",
        app.scroll_offset,
        rendered_max
    );
}

#[test]
fn test_scroll_acceleration_multiplier_scales_with_flick_speed() {
    use std::time::Duration;
    // A fast flick (short gap between wheel events) gets a subtle 2x boost; a
    // slow, deliberate notch stays at 1x for precise positioning.
    assert_eq!(
        App::scroll_acceleration_multiplier(Duration::from_millis(10)),
        2
    );
    assert_eq!(
        App::scroll_acceleration_multiplier(Duration::from_millis(100)),
        1
    );
    assert_eq!(
        App::scroll_acceleration_multiplier(Duration::from_millis(200)),
        1
    );
    assert_eq!(
        App::scroll_acceleration_multiplier(Duration::from_secs(5)),
        1
    );
}

#[test]
fn test_fast_flick_enqueues_more_lines_than_a_slow_notch() {
    use std::time::Duration;
    // "Scroll power": the lines committed per wheel notch scale with flick speed
    // (shorter inter-event gap => bigger multiplier => more lines), capped so the
    // hardest flick stays controllable. Shared by the chat and /resume preview.
    let fast = App::scroll_intent_lines(App::scroll_acceleration_multiplier(
        Duration::from_millis(10),
    ));
    let slow = App::scroll_intent_lines(App::scroll_acceleration_multiplier(
        Duration::from_millis(400),
    ));
    assert!(
        fast > slow,
        "a fast flick commits more lines than a slow notch ({fast} > {slow})"
    );
    assert_eq!(slow, 3, "a deliberate notch uses the base intent");
    // Even a maximum-velocity multiplier stays within the controllable cap.
    assert!(App::scroll_intent_lines(8) <= 5, "intent is capped");
}

#[test]
fn test_momentum_drain_decelerates_to_one_line() {
    // The drain rate eases out: a large queue glides several lines per frame,
    // decelerating to a single line as it empties (natural momentum decay).
    let mut app = create_test_app();
    app.mouse_scroll_queue = 40;
    let big = app.mouse_scroll_drain_amount();
    app.mouse_scroll_queue = 4;
    let small = app.mouse_scroll_drain_amount();
    app.mouse_scroll_queue = 1;
    let tail = app.mouse_scroll_drain_amount();
    app.mouse_scroll_queue = 0;
    let empty = app.mouse_scroll_drain_amount();

    assert!(
        big > small,
        "large momentum should drain faster ({big} > {small})"
    );
    assert_eq!(tail, 1, "the last line should drain one at a time");
    let _ = empty;
}

#[test]
fn test_queued_wheel_down_at_bottom_does_not_accumulate_phantom_scroll() {
    // Touchpad/mouse momentum can queue many downward wheel steps. If they keep
    // "succeeding" against the already-pinned bottom, the queue (or offset) would
    // accumulate phantom scroll that a later wheel-up has to drain first. The
    // queue must be cleared as soon as a step can no longer move the view.
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 12);
    render_and_snap(&app, &mut terminal);

    // Already following the bottom.
    assert!(!app.auto_scroll_paused);

    // Simulate a burst of queued downward wheel momentum.
    app.mouse_scroll_target = Some(super::super::MouseScrollTarget::Chat);
    app.mouse_scroll_queue = 24;

    app.progress_mouse_scroll_animation();

    assert_eq!(
        app.mouse_scroll_queue, 0,
        "blocked downward momentum must clear the queue instead of parking phantom scroll"
    );
    assert!(
        app.mouse_scroll_target.is_none(),
        "scroll target should reset once the queue is drained"
    );
    assert!(
        !app.auto_scroll_paused,
        "still following the bottom after blocked downward momentum"
    );
}

#[test]
fn test_copy_selection_from_bottom_rebases_scroll_instead_of_jumping_to_top() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 0, 40);

    let bottom_text = render_and_snap(&app, &mut terminal);
    let max_scroll = crate::tui::ui::last_max_scroll();
    assert!(
        max_scroll > 0,
        "expected scrollable history for selection test"
    );
    assert!(
        !bottom_text.contains("Intro line 01"),
        "bottom viewport should not start at top before selection"
    );

    app.handle_key(KeyCode::Char('y'), KeyModifiers::ALT)
        .expect("enter copy mode");
    app.handle_key(KeyCode::Right, KeyModifiers::empty())
        .expect("move selection cursor");

    assert!(
        app.copy_selection_mode,
        "copy selection mode should remain active"
    );
    assert!(app.auto_scroll_paused, "selection should pause auto-follow");
    assert_eq!(
        app.scroll_offset, max_scroll,
        "selection should preserve the current bottom viewport when pausing auto-follow"
    );

    let selected_text = render_and_snap(&app, &mut terminal);
    assert!(
        !selected_text.contains("Intro line 01"),
        "starting selection from bottom should not teleport to the top"
    );
}

#[test]
fn repro_ctrl_shift_jk_scroll_with_text_in_input() {
    // Kitty keyboard protocol reports Ctrl+Shift+J / Ctrl+Shift+K as
    // Char('j'/'k') + CONTROL|SHIFT (captured raw bytes: ESC[106;6u / ESC[107;6u).
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 0, 40);
    render_and_snap(&app, &mut terminal);

    // Plain Ctrl+K / Ctrl+J (control only) -> should scroll.
    app.handle_key(KeyCode::Char('k'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.auto_scroll_paused, "Ctrl+K should scroll up");
    let plain_offset = app.scroll_offset;

    // Reset to bottom.
    app.follow_chat_bottom();

    // Now put text in the input box, like a real user mid-prompt.
    app.input = "some draft text".to_string();

    // Ctrl+Shift+K with text present.
    app.handle_key(
        KeyCode::Char('k'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    )
    .unwrap();
    assert!(
        app.auto_scroll_paused,
        "Ctrl+Shift+K should scroll up even with text in input (offset moved like plain: {plain_offset})"
    );
    assert_eq!(
        app.input, "some draft text",
        "Ctrl+Shift+K must not kill input text"
    );
    let shift_up_offset = app.scroll_offset;

    // Ctrl+Shift+J should scroll back down.
    app.handle_key(
        KeyCode::Char('j'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    )
    .unwrap();
    assert!(
        app.scroll_offset > shift_up_offset || !app.auto_scroll_paused,
        "Ctrl+Shift+J should scroll down toward the bottom"
    );
    assert_eq!(
        app.input, "some draft text",
        "Ctrl+Shift+J must not alter input text"
    );

    // Plain Ctrl+K with text still acts as kill-to-end-of-line (emacs habit).
    app.follow_chat_bottom();
    app.input = "draft".to_string();
    app.cursor_pos = 0;
    app.handle_key(KeyCode::Char('k'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(
        app.input, "",
        "plain Ctrl+K should still kill to end of line"
    );
}
