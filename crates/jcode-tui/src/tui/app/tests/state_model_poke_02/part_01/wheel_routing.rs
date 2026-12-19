// Purpose: Route native scroll messages, wheel events and diagram border drags through the hovered region.
// Invariants: Keep overlay and pane movement independent of keyboard focus and guard the Unix socket round trip.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/handterm_native_scroll.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_mouse_scroll_events_are_classified_as_scroll_only() {
    let _lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 36);
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    let before_chat = render_and_snap(&app, &mut terminal);
    assert!(
        crate::tui::ui::last_max_scroll() > 2,
        "chat fixture must have real rendered scrollable content"
    );

    // Chat scrolling intentionally redraws immediately while streaming. A
    // changed offset and rendered viewport distinguish this from an ignored
    // wheel event or a wheel event sent to an empty, unrendered transcript.
    let chat_scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });
    assert!(app.auto_scroll_paused);
    assert!(app.scroll_offset > 0, "chat wheel must move the viewport");
    assert!(
        !chat_scroll_only,
        "chat wheel events should request immediate redraw during streaming"
    );
    let after_chat = render_and_snap(&app, &mut terminal);
    assert_ne!(after_chat, before_chat, "chat scroll must be visible");

    // Overlays retain the deferrable scroll-only classification. Keep a
    // positive classification check as well as actual scrolling so this test
    // cannot pass if every event simply returns false or does nothing.
    app.help_scroll = Some(0);
    let before_help = render_and_snap(&app, &mut terminal);
    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });
    assert!(
        scroll_only,
        "help overlay wheel events should remain deferrable during streaming"
    );
    assert!(
        app.help_scroll.is_some_and(|offset| offset > 0),
        "help wheel must move the overlay"
    );
    let after_help = render_and_snap(&app, &mut terminal);
    assert_ne!(after_help, before_help, "help scroll must be visible");

    app.help_scroll = None;
    render_and_snap(&app, &mut terminal);
    let non_scroll = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(!non_scroll, "clicks should still redraw immediately");
}

#[test]
fn test_handterm_native_scroll_command_updates_chat_offset() {
    // Use an app with real scrollable content and draw it, so the renderer
    // records a non-zero max scroll. Since the phantom-offset fix,
    // scroll_down treats a rendered max of 0 (e.g. an undrawn or empty
    // transcript) as "already at the bottom" and snaps back to follow mode.
    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 24);
    app.auto_scroll_paused = true;
    app.scroll_offset = 6;
    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("draw failed");
    crate::tui::ui::record_layout_snapshot(Rect::new(0, 0, 50, 12), None, None, None);
    assert!(
        crate::tui::ui::last_max_scroll() > 7,
        "scroll test content should exceed the viewport"
    );

    app.apply_handterm_native_scroll(super::super::handterm_native_scroll::HostToApp::Scroll {
        pane: super::super::handterm_native_scroll::PaneKind::Chat,
        delta: -2,
    });
    assert_eq!(
        app.scroll_offset, 5,
        "the first row should render immediately"
    );
    assert_eq!(
        app.mouse_scroll_queue, -1,
        "the second row should remain queued"
    );
    app.progress_mouse_scroll_animation();
    assert_eq!(app.scroll_offset, 4);

    app.apply_handterm_native_scroll(super::super::handterm_native_scroll::HostToApp::Scroll {
        pane: super::super::handterm_native_scroll::PaneKind::Chat,
        delta: 3,
    });
    assert_eq!(
        app.scroll_offset, 5,
        "the first row should render immediately"
    );
    assert_eq!(
        app.mouse_scroll_queue, 2,
        "later rows should animate on ticks"
    );
    app.progress_mouse_scroll_animation();
    assert_eq!(
        app.scroll_offset, 6,
        "the queued rows should be revealed separately"
    );
    assert_eq!(app.mouse_scroll_queue, 1);
    app.progress_mouse_scroll_animation();
    assert_eq!(app.scroll_offset, 7);
}

#[cfg(unix)]
#[test]
fn test_handterm_native_scroll_client_roundtrips_over_socket() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;

    let _lock = crate::storage::lock_test_env();
    let _render_lock = scroll_render_test_lock();
    let dir = tempfile::tempdir().expect("tempdir");
    let socket_path = dir.path().join("handterm-scroll.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind unix listener");
    jcode_env::set_var("HANDTERM_NATIVE_SCROLL_SOCKET", &socket_path);

    let mut client =
        super::super::handterm_native_scroll::HandtermNativeScrollClient::connect_from_env()
            .expect("native scroll client should connect from env");
    let (mut server, _) = listener.accept().expect("accept client");
    server
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("set read timeout");

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 24);
    app.auto_scroll_paused = true;
    app.scroll_offset = 6;
    let _ = render_and_snap(&app, &mut terminal);

    client.sync_from_app(&app);

    let mut buf = [0u8; 4096];
    let n = server.read(&mut buf).expect("read pane snapshot");
    let line = std::str::from_utf8(&buf[..n]).expect("utf8 snapshot");
    assert!(line.contains("pane_snapshot"));
    assert!(line.contains("chat"));
    assert!(line.contains("\"position\":6"));

    server
        .write_all(b"{\"type\":\"scroll\",\"pane\":\"chat\",\"delta\":-2}\n")
        .expect("write host scroll command");

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let command = runtime
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(1), client.recv())
                .await
                .expect("timeout waiting for scroll command")
        })
        .expect("scroll command should arrive");

    app.apply_handterm_native_scroll(command);
    assert_eq!(app.scroll_offset, 5);
    assert_eq!(app.mouse_scroll_queue, -1);
    app.progress_mouse_scroll_animation();
    assert_eq!(app.scroll_offset, 4);

    jcode_env::remove_var("HANDTERM_NATIVE_SCROLL_SOCKET");
}

#[test]
fn test_mouse_scroll_help_overlay_updates_help_scroll() {
    let mut app = create_test_app();
    app.help_scroll = Some(5);

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        scroll_only,
        "help overlay mouse wheel should be scroll-only"
    );
    assert_eq!(app.help_scroll, Some(8));

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(scroll_only);
    assert_eq!(app.help_scroll, Some(5));
}

#[test]
fn test_mouse_scroll_changelog_overlay_updates_changelog_scroll() {
    let mut app = create_test_app();
    app.changelog_scroll = Some(2);

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(
        scroll_only,
        "changelog overlay mouse wheel should be scroll-only"
    );
    assert_eq!(app.changelog_scroll, Some(0));

    let scroll_only = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::empty(),
    });

    assert!(scroll_only);
    assert_eq!(app.changelog_scroll, Some(3));
}

#[test]
fn test_mouse_scroll_over_diagram_pans_hovered_pane_without_changing_focus() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(120, 30, 0, 80);
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    app.diagram_pane_position = crate::config::DiagramPanePosition::Side;
    app.diagram_pane_ratio = 40;
    app.diagram_pane_ratio_from = 40;
    app.diagram_pane_ratio_target = 40;
    app.diagram_pane_anim_start = None;
    app.diagram_focus = false;

    crate::tui::mermaid::clear_active_diagrams();
    crate::tui::mermaid::register_active_diagram(0x444, 900, 450, None);
    let _ = render_and_snap(&app, &mut terminal);
    let max_scroll = crate::tui::ui::last_max_scroll();
    assert!(max_scroll > 2, "expected scrollable chat content");
    for (position, messages_area, diagram_area) in [
        (
            crate::config::DiagramPanePosition::Side,
            Rect::new(0, 0, 80, 30),
            Rect::new(80, 0, 40, 30),
        ),
        (
            crate::config::DiagramPanePosition::Top,
            Rect::new(0, 12, 120, 18),
            Rect::new(0, 0, 120, 12),
        ),
    ] {
        app.diagram_pane_position = position;
        crate::tui::ui::record_layout_snapshot(messages_area, Some(diagram_area), None, None);
        for focused in [false, true] {
            for (column, row) in [
                (diagram_area.x, diagram_area.y),
                (diagram_area.x + 10, diagram_area.y + 5),
                (diagram_area.right() - 1, diagram_area.bottom() - 1),
            ] {
                for (kind, expected) in [
                    (MouseEventKind::ScrollUp, (5, 4)),
                    (MouseEventKind::ScrollDown, (5, 6)),
                    (MouseEventKind::ScrollLeft, (4, 5)),
                    (MouseEventKind::ScrollRight, (6, 5)),
                ] {
                    app.diagram_focus = focused;
                    app.diagram_scroll_x = 5;
                    app.diagram_scroll_y = 5;

                    let scroll_only = app.handle_mouse_event(MouseEvent {
                        kind,
                        column,
                        row,
                        modifiers: KeyModifiers::empty(),
                    });

                    assert!(scroll_only, "diagram wheel should be scroll-only");
                    assert_eq!((app.diagram_scroll_x, app.diagram_scroll_y), expected);
                    assert_eq!(app.diagram_focus, focused, "hover must not steal focus");
                    assert!(
                        !app.auto_scroll_paused,
                        "hover must not pause chat auto-scroll"
                    );
                    assert_eq!(app.scroll_offset, 0, "hover must not scroll chat");
                    assert_eq!(app.mouse_scroll_queue, 0);
                    assert_eq!(app.mouse_scroll_target, None);
                    assert_eq!(app.diagram_pane_ratio, 40);
                    assert_eq!(app.diagram_pane_ratio_from, 40);
                    assert_eq!(app.diagram_pane_ratio_target, 40);
                    assert!(app.diagram_pane_anim_start.is_none());
                }
            }
        }
    }

    crate::tui::mermaid::clear_active_diagrams();
}

#[test]
fn test_mouse_scroll_over_chat_ignores_diagram_keyboard_focus() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(120, 30, 0, 80);
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    app.diagram_pane_position = crate::config::DiagramPanePosition::Side;
    app.diagram_focus = true;

    crate::tui::mermaid::register_active_diagram(0x447, 900, 450, None);
    let _ = render_and_snap(&app, &mut terminal);
    assert!(crate::tui::ui::last_max_scroll() > 2);
    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 80, 30),
        Some(Rect::new(80, 0, 40, 30)),
        None,
        None,
    );
    app.diagram_scroll_x = 5;
    app.diagram_scroll_y = 5;

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 79,
        row: 10,
        modifiers: KeyModifiers::empty(),
    });

    assert!(app.auto_scroll_paused);
    assert_ne!(app.scroll_offset, 0);
    assert_eq!((app.diagram_scroll_x, app.diagram_scroll_y), (5, 5));
    assert!(app.diagram_focus, "wheel must not change keyboard focus");

    crate::tui::mermaid::clear_active_diagrams();
}

#[test]
fn test_mouse_scroll_over_diagram_at_top_does_not_scroll_chat() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    app.diagram_pane_position = crate::config::DiagramPanePosition::Side;
    app.diagram_focus = true;
    app.diagram_scroll_y = 0;

    crate::tui::mermaid::clear_active_diagrams();
    crate::tui::mermaid::register_active_diagram(0x446, 900, 450, None);
    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 80, 30),
        Some(Rect::new(80, 0, 40, 30)),
        None,
        None,
    );

    for focused in [false, true] {
        app.diagram_focus = focused;
        let scroll_only = app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 90,
            row: 10,
            modifiers: KeyModifiers::empty(),
        });

        assert!(
            scroll_only,
            "hovered diagram owns wheel events even at its limit"
        );
        assert_eq!(app.diagram_scroll_y, 0);
        assert_eq!(app.diagram_focus, focused);
        assert_eq!(
            app.mouse_scroll_target, None,
            "must not enqueue chat scrolling"
        );
    }

    crate::tui::mermaid::clear_active_diagrams();
}

#[test]
fn test_dragging_diagram_border_resizes_immediately_without_animation() {
    let mut app = create_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
    app.diagram_pane_enabled = true;
    app.diagram_pane_position = crate::config::DiagramPanePosition::Side;
    app.diagram_pane_ratio = 40;
    app.diagram_pane_ratio_from = 40;
    app.diagram_pane_ratio_target = 40;
    app.diagram_pane_anim_start = Some(Instant::now());
    app.diagram_pane_dragging = false;

    crate::tui::mermaid::clear_active_diagrams();
    crate::tui::mermaid::register_active_diagram(0x445, 900, 450, None);
    crate::tui::ui::record_layout_snapshot(
        Rect::new(0, 0, 80, 30),
        Some(Rect::new(80, 0, 40, 30)),
        None,
        None,
    );

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 80,
        row: 10,
        modifiers: KeyModifiers::empty(),
    });
    assert!(app.diagram_pane_dragging);

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 72,
        row: 10,
        modifiers: KeyModifiers::empty(),
    });

    assert_eq!(app.diagram_pane_ratio, 40);
    assert_eq!(app.diagram_pane_ratio_from, 40);
    assert_eq!(app.diagram_pane_ratio_target, 40);
    assert!(app.diagram_pane_anim_start.is_none());

    crate::tui::mermaid::clear_active_diagrams();
}
