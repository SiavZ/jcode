// Purpose: Exercise mouse wheel redraws and local and remote typing with scroll lock.
// Invariants: Keep wheel input out of history and follow the bottom on typing only when unlocked.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/typing_scroll.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_chat_mouse_scroll_requests_immediate_redraw_during_streaming() {
    let _lock = scroll_render_test_lock();

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 36);
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    let before = render_and_snap(&app, &mut terminal);
    assert!(
        crate::tui::ui::last_max_scroll() > 2,
        "expected scrollable chat content"
    );

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        app.auto_scroll_paused,
        "scroll state should update immediately"
    );
    assert_ne!(
        app.scroll_offset, 0,
        "scroll offset should change immediately"
    );
    assert!(
        !scroll_only,
        "chat mouse wheel scrolls should request immediate redraw while streaming"
    );

    let after = render_and_snap(&app, &mut terminal);
    assert_ne!(after, before, "immediate redraw should make scroll visible");
}

#[test]
fn test_chat_mouse_wheel_scroll_does_not_recall_prompt_history() {
    let _lock = scroll_render_test_lock();

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 36);
    render_and_snap(&app, &mut terminal);
    assert!(app.input.is_empty());
    assert!(
        crate::tui::ui::last_max_scroll() > 2,
        "expected scrollable chat content"
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        app.input.is_empty(),
        "mouse-wheel scrolling must not copy the previous prompt into the editor"
    );
    assert!(app.auto_scroll_paused, "wheel-up should pause auto-scroll");
    assert_ne!(app.scroll_offset, 0, "wheel-up should move the transcript");
}

#[test]
fn test_chat_mouse_scroll_down_reaches_bottom_without_dead_zone() {
    let _lock = scroll_render_test_lock();

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 36);
    render_and_snap(&app, &mut terminal);
    let bottom_scroll = crate::tui::ui::last_resolved_chat_scroll();

    assert!(
        crate::tui::ui::last_max_scroll() > 2,
        "expected scrollable chat content"
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });
    render_and_snap(&app, &mut terminal);
    let scrolled_up_scroll = crate::tui::ui::last_resolved_chat_scroll();
    assert!(
        scrolled_up_scroll < bottom_scroll,
        "first wheel-up should move the resolved transcript viewport"
    );
    assert!(app.auto_scroll_paused);

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });
    render_and_snap(&app, &mut terminal);
    let back_at_bottom_scroll = crate::tui::ui::last_resolved_chat_scroll();

    assert_eq!(
        back_at_bottom_scroll, bottom_scroll,
        "one opposite wheel detent should return to bottom"
    );
    assert!(
        !app.auto_scroll_paused,
        "state should follow bottom as soon as the rendered viewport reaches bottom"
    );
}

#[test]
fn test_remote_typing_resumes_bottom_follow_mode() {
    let mut app = create_test_app();
    app.scroll_offset = 7;
    app.auto_scroll_paused = true;

    app.handle_remote_char_input('x');

    assert_eq!(app.input, "x");
    assert_eq!(app.cursor_pos, 1);
    assert_eq!(app.scroll_offset, 0);
    assert!(
        !app.auto_scroll_paused,
        "typing in remote mode should follow newest content, not pin top"
    );
}

#[test]
fn test_local_typing_resumes_bottom_follow_mode() {
    let mut app = create_test_app();
    app.scroll_offset = 7;
    app.auto_scroll_paused = true;

    app.handle_key(KeyCode::Char('x'), KeyModifiers::empty())
        .unwrap();

    assert_eq!(app.input, "x");
    assert_eq!(app.cursor_pos, 1);
    assert_eq!(app.scroll_offset, 0);
    assert!(
        !app.auto_scroll_paused,
        "local typing should follow newest content just like remote typing"
    );
}

#[test]
fn test_local_typing_snaps_rendered_viewport_to_bottom_in_one_frame() {
    let _lock = scroll_render_test_lock();
    crate::tui::ui::clear_test_render_state_for_tests();

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 32);
    let _ = render_and_snap(&app, &mut terminal);
    let max_scroll = crate::tui::ui::last_max_scroll();
    assert!(
        max_scroll > 8,
        "expected a long transcript, got {max_scroll}"
    );

    app.auto_scroll_paused = true;
    app.scroll_offset = max_scroll - 8;
    let _ = render_and_snap(&app, &mut terminal);
    assert_eq!(crate::tui::ui::last_resolved_chat_scroll(), max_scroll - 8);

    app.handle_key(KeyCode::Char('x'), KeyModifiers::empty())
        .unwrap();
    let _ = render_and_snap(&app, &mut terminal);

    assert_eq!(
        crate::tui::ui::last_resolved_chat_scroll(),
        crate::tui::ui::last_max_scroll(),
        "typing should explicitly snap to the exact transcript tail, not use content catch-up"
    );
}

#[test]
fn test_local_alt_s_toggles_typing_scroll_lock() {
    let mut app = create_test_app();

    app.handle_key(KeyCode::Char('s'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(
        app.status_notice(),
        Some("Typing scroll lock: ON - typing stays at current chat position".to_string())
    );

    app.handle_key(KeyCode::Char('s'), KeyModifiers::ALT)
        .unwrap();
    assert_eq!(
        app.status_notice(),
        Some("Typing scroll lock: OFF - typing follows chat bottom".to_string())
    );
}

#[test]
fn test_remote_typing_scroll_lock_preserves_scroll_position() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.scroll_offset = 7;
    app.auto_scroll_paused = true;

    rt.block_on(app.handle_remote_key(KeyCode::Char('s'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    app.handle_remote_char_input('x');

    assert_eq!(app.input, "x");
    assert_eq!(app.cursor_pos, 1);
    assert_eq!(app.scroll_offset, 7);
    assert!(
        app.auto_scroll_paused,
        "typing scroll lock should preserve paused scroll state"
    );
}

#[test]
fn test_local_typing_scroll_lock_preserves_scroll_position() {
    let mut app = create_test_app();
    app.scroll_offset = 7;
    app.auto_scroll_paused = true;

    app.handle_key(KeyCode::Char('s'), KeyModifiers::ALT)
        .unwrap();
    app.handle_key(KeyCode::Char('x'), KeyModifiers::empty())
        .unwrap();

    assert_eq!(app.input, "x");
    assert_eq!(app.cursor_pos, 1);
    assert_eq!(app.scroll_offset, 7);
    assert!(
        app.auto_scroll_paused,
        "typing scroll lock should preserve local paused scroll state"
    );
}

#[test]
fn test_remote_typing_scroll_lock_can_be_toggled_back_off() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.scroll_offset = 7;
    app.auto_scroll_paused = true;

    rt.block_on(app.handle_remote_key(KeyCode::Char('s'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    rt.block_on(app.handle_remote_key(KeyCode::Char('s'), KeyModifiers::ALT, &mut remote))
        .unwrap();
    app.handle_remote_char_input('x');

    assert_eq!(app.scroll_offset, 0);
    assert!(
        !app.auto_scroll_paused,
        "typing should resume following chat bottom after disabling the lock"
    );
}
