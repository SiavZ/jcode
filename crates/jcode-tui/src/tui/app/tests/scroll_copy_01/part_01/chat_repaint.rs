// Purpose: Inspect actual terminal cells, prepared geometry and status rows across redraws.
// Invariants: Preserve borders and pinned status placement and clear stale glyphs after scrolling or progress updates.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

#[test]
fn test_blockquote_paragraph_border_is_continuous_in_terminal_cells() {
    let _lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_blockquote_copy_test_app();
    app.diagram_mode = crate::config::DiagramDisplayMode::None;
    app.diagram_pane_enabled = false;
    app.display_messages[1].content =
        "Draft only:\n\n> Hello,\n>\n> A quoted paragraph.\n>\n> Thanks,\n> Someone\n\nOutside the quote."
            .to_string();
    app.bump_display_messages_version();
    let screen = render_and_snap(&app, &mut terminal);
    let rows: Vec<_> = screen.lines().collect();
    let start = rows
        .iter()
        .position(|line| line.contains("│ Hello,"))
        .unwrap();
    let end = rows
        .iter()
        .position(|line| line.contains("│ Someone"))
        .unwrap();
    let gutter_x = rows[start].chars().position(|ch| ch == '│').unwrap();
    assert_eq!(end - start, 5, "paragraph spacing changed:\n{screen}");
    let buffer = terminal.backend().buffer();
    for y in start..=end {
        assert_eq!(
            buffer[(gutter_x as u16, y as u16)].symbol(),
            "│",
            "gap on row {y}:\n{screen}"
        );
    }
    assert_eq!(buffer[(gutter_x as u16, (start - 1) as u16)].symbol(), " ");
    assert_eq!(buffer[(gutter_x as u16, (end + 1) as u16)].symbol(), " ");
    eprintln!(
        "Verified six continuous quote-border cells, including two paragraph separators:\n{}",
        rows[start..=end].join("\n")
    );
}

#[test]
fn test_armed_new_session_mode_shows_input_hint_and_indicator() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    app.input = "draft prompt".to_string();
    app.cursor_pos = app.input.len();
    app.handle_key(KeyCode::Char(' '), KeyModifiers::SUPER)
        .expect("Super+Space should arm new-session mode");

    let backend = ratatui::backend::TestBackend::new(60, 8);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let rendered = render_and_snap(&app, &mut terminal);

    assert!(
        rendered.contains("↗ Next prompt opens a new session"),
        "rendered UI should show armed-mode hint, got:\n{}",
        rendered
    );
    assert!(
        rendered.contains("↗"),
        "rendered UI should show armed-mode indicator icon, got:\n{}",
        rendered
    );
}

#[test]
fn test_chat_native_scrollbar_hidden_when_content_fits() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    app.chat_native_scrollbar = true;
    app.display_messages = vec![DisplayMessage {
        role: "assistant".to_string(),
        content: "short response".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: None,
    }];
    app.bump_display_messages_version();
    app.session.short_name = Some("test".to_string());
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;

    let backend = ratatui::backend::TestBackend::new(60, 24);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let text = render_and_snap(&app, &mut terminal);

    assert_eq!(crate::tui::ui::last_max_scroll(), 0);
    for glyph in ["╷", "╵", "╎"] {
        assert!(
            !text.contains(glyph),
            "did not expect scrollbar glyph {glyph:?} when content fits:\n{text}"
        );
    }
}

#[test]
fn test_chat_native_scrollbar_hides_scroll_counters() {
    let _lock = scroll_render_test_lock();

    let (mut app, mut terminal) = create_scroll_test_app(50, 12, 0, 24);
    app.chat_native_scrollbar = true;
    app.auto_scroll_paused = true;

    let _ = render_and_snap(&app, &mut terminal);
    let max_scroll = crate::tui::ui::last_max_scroll();
    assert!(
        max_scroll > 2,
        "expected scrollable content, got max_scroll={max_scroll}"
    );

    app.scroll_offset = max_scroll / 2;
    let text = render_and_snap(&app, &mut terminal);
    let scroll = app.scroll_offset.min(crate::tui::ui::last_max_scroll());
    let remaining = crate::tui::ui::last_max_scroll().saturating_sub(scroll);

    assert!(
        text.contains('╷') || text.contains('•'),
        "expected native scrollbar thumb to render:\n{text}"
    );
    assert!(
        !text.contains('╎'),
        "did not expect dotted scrollbar track to render:\n{text}"
    );
    assert!(
        !text.contains(&format!("↑{scroll}")),
        "top scroll counter should be hidden when native scrollbar is visible:\n{text}"
    );
    assert!(
        !text.contains(&format!("↓{remaining}")),
        "bottom scroll counter should be hidden when native scrollbar is visible:\n{text}"
    );
}

#[test]
fn test_streaming_repaint_does_not_leave_bracket_artifact() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let backend = ratatui::backend::TestBackend::new(90, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.streaming.streaming_text = "[".to_string();
    let _ = render_and_snap(&app, &mut terminal);

    app.streaming.streaming_text = "Process A: |██████████|".to_string();
    let text = render_and_snap(&app, &mut terminal);

    assert!(
        text.contains("Process A:"),
        "expected updated streaming prefix to be visible"
    );
    assert!(
        text.contains("████"),
        "expected updated streaming progress bar to be visible"
    );
    assert!(
        !text.lines().any(|line| line.trim() == "["),
        "stale independent '[' artifact should not persist after repaint"
    );
}

#[test]
fn test_queued_file_activity_repaint_does_not_leave_trailing_digit_artifact() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    let backend = ratatui::backend::TestBackend::new(140, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.pending_soft_interrupts = vec!["⚠️ File activity: a.rs 1-9999".to_string()];
    let first = render_and_snap(&app, &mut terminal);
    assert!(
        first.contains("1-9999"),
        "expected initial queued alert to render fully, got:\n{first}"
    );

    app.pending_soft_interrupts = vec!["⚠️ File activity: a.rs 1-9".to_string()];
    let second = render_and_snap(&app, &mut terminal);

    assert!(
        second.contains("⚠ File activity:"),
        "expected queued alert to use width-stable warning glyph, got:\n{second}"
    );
    assert!(
        !second.contains("⚠️ File activity:"),
        "queued alert should not use emoji warning presentation in repaint-sensitive UI:\n{second}"
    );
    assert!(
        second.contains("a.rs 1-9"),
        "expected updated queued alert to render, got:\n{second}"
    );
    assert!(
        !second.contains("1-9999"),
        "stale trailing digits from the previous queued alert should not persist after repaint:\n{second}"
    );
}

#[test]
fn test_notification_file_activity_repaint_does_not_leave_trailing_digit_artifact() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    let backend = ratatui::backend::TestBackend::new(140, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    app.status_notice = Some((
        "File activity · /home/jeremy/jcode/src/lib.rs · read lines 1-9999".to_string(),
        std::time::Instant::now(),
    ));
    let first = render_and_snap(&app, &mut terminal);
    assert!(
        first.contains("1-9999"),
        "expected initial notification to render fully"
    );

    app.status_notice = Some((
        "File activity · /home/jeremy/jcode/src/lib.rs · read lines 1-9".to_string(),
        std::time::Instant::now(),
    ));
    let second = render_and_snap(&app, &mut terminal);

    assert!(
        second.contains("read lines 1-9"),
        "expected updated notification to render, got:\n{second}"
    );
    assert!(
        !second.contains("1-9999"),
        "stale trailing digits from the previous notification should not persist after repaint:\n{second}"
    );
}

#[test]
fn test_file_activity_scroll_reproduces_trailing_ghost_after_native_scroll_like_mutation() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    let backend = ratatui::backend::TestBackend::new(120, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    let mut lines = vec![
        "⚠️ File activity: /home/jeremy/jcode/src/lib.rs - amber previously read this file: read lines 1-9"
            .to_string(),
    ];
    for idx in 1..=40 {
        lines.push(format!("filler line {idx:02}"));
    }

    // Join as separate markdown paragraphs: the repro depends on the file
    // activity line owning its row with trailing blank cells (so a blank->blank
    // diff skips repainting the injected ghost). Single newlines now soft-wrap
    // into one flowing paragraph, which would repaint over the ghost cells.
    app.display_messages = vec![DisplayMessage::assistant(lines.join("\n\n"))];
    app.bump_display_messages_version();
    app.auto_scroll_paused = true;
    app.scroll_offset = 0;

    // The transcript begins with the persistent header, which can be taller
    // than this 12-row viewport. Scroll until the file activity line is
    // actually on screen instead of assuming it sits at the top.
    let mut clean = render_and_snap(&app, &mut terminal);
    while !clean.contains("read lines") && app.scroll_offset < 200 {
        app.scroll_offset += 1;
        clean = render_and_snap(&app, &mut terminal);
    }
    let target_row = clean
        .lines()
        .position(|line| line.contains("read lines"))
        .unwrap_or_else(|| panic!("expected file activity line to be visible, got:\n{clean}"));
    let target_line = clean.lines().nth(target_row).expect("target line text");
    // Check only the injected row: the header and status line show the cwd and
    // the session name, either of which can contain a 'Z'.
    assert!(
        !target_line.contains('Z'),
        "ghost marker must not be present before injection:\n{clean}"
    );
    let trail_start = target_line
        .find("read lines 1-9")
        .expect("expected file activity suffix")
        + "read lines 1-9".len();

    let ghost = ratatui::buffer::Buffer::with_lines(["ZZZZ"]);
    let updates = ghost
        .content()
        .iter()
        .enumerate()
        .map(|(idx, cell)| (trail_start as u16 + idx as u16, target_row as u16, cell));
    terminal
        .backend_mut()
        .draw(updates)
        .expect("inject trailing nines after file activity line");

    app.scroll_offset += 1;
    let scrolled = render_and_snap(&app, &mut terminal);

    assert!(
        scrolled
            .lines()
            .nth(target_row)
            .is_some_and(|line| line.contains('Z')),
        "expected an injected ghost marker to remain after scroll-like repaint:\n{scrolled}"
    );
}

#[test]
fn renderer_publishes_the_prepared_frame_as_geometry() {
    let _lock = scroll_render_test_lock();
    let (app, mut terminal) = create_scroll_test_app(100, 30, 0, 60);
    render_and_snap(&app, &mut terminal);

    // The retained frame *is* the published geometry: its total must agree with
    // the scalar the rest of the code reads, and its section ranges must tile
    // the wrapped row vector with no gaps so an anchor can index into it.
    let frame = crate::tui::ui::last_chat_frame().expect("frame published after a render");
    assert_eq!(
        frame.total_wrapped_lines(),
        crate::tui::ui::last_total_wrapped_lines()
    );
    let mut next_start = 0;
    for section in &frame.sections {
        assert_eq!(
            section.line_start, next_start,
            "section ranges must be contiguous"
        );
        next_start += section.prepared.wrapped_lines.len();
    }
    assert_eq!(next_start, frame.total_wrapped_lines());

    // A narrower window re-lays the frame out: same handle, new ranges.
    let mut narrow = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 30)).unwrap();
    render_and_snap(&app, &mut narrow);
    let narrow_frame = crate::tui::ui::last_chat_frame().expect("frame published after a render");
    assert_eq!(
        narrow_frame.total_wrapped_lines(),
        crate::tui::ui::last_total_wrapped_lines()
    );
    assert!(
        narrow_frame.total_wrapped_lines() > frame.total_wrapped_lines(),
        "narrowing must wrap into more rows: {} vs {}",
        narrow_frame.total_wrapped_lines(),
        frame.total_wrapped_lines()
    );
}

#[test]
fn retained_frame_row_matches_the_rendered_screen() {
    // Integration check across the draw boundary: a consumer outside `draw`
    // resolves a row index against the retained frame, so that row has to be
    // what is actually rendered at the top of the chat viewport.
    let _lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 0, 60);
    app.auto_scroll_paused = false;
    render_and_snap(&app, &mut terminal);
    app.scroll_up(20);
    render_and_snap(&app, &mut terminal);

    let scroll = crate::tui::ui::last_resolved_chat_scroll();
    assert!(scroll > 0, "fixture must be scrolled into history");
    let frame = crate::tui::ui::last_chat_frame().expect("frame published after a render");
    let top_row = frame
        .wrapped_plain_line(scroll)
        .expect("resolved row is in range")
        .trim()
        .to_string();

    let area = crate::tui::ui::last_layout_snapshot()
        .expect("layout snapshot")
        .messages_area;
    let first_chat_line = buffer_to_text(&terminal)
        .lines()
        .skip(area.y as usize)
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();

    assert!(!top_row.is_empty(), "frame row must carry text");
    // Floating widgets share the screen row but are outside the retained transcript.
    assert!(
        first_chat_line.starts_with(&top_row),
        "retained transcript row {top_row:?} must lead the rendered row {first_chat_line:?}"
    );
}

/// Real App: the session status line is always pinned as the last row, with
/// a pink model, and scrolling (up or down, at the bottom or not) never hides
/// it or shows an elastic countdown.
#[test]
fn status_line_is_always_pinned_with_pink_model_on_real_app() {
    let _lock = scroll_render_test_lock();
    for width in [120u16, 60] {
        let (mut app, mut terminal) = create_scroll_test_app(width, 30, 0, 36);
        let pink = ratatui::style::Color::Rgb(255, 135, 200);
        let last_row_pink_cells = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            let buf = terminal.backend().buffer();
            let y = buf.area.height - 1;
            (0..buf.area.width)
                .filter(|&x| buf[(x, y)].fg == pink && buf[(x, y)].symbol().trim() != "")
                .count()
        };

        let at_rest = render_and_snap(&app, &mut terminal);
        assert!(!at_rest.contains("(overscroll"), "w={width}: {at_rest}");
        assert!(
            last_row_pink_cells(&terminal) >= 3,
            "pinned pink model at rest (w={width}): {at_rest}"
        );

        for kind in [
            MouseEventKind::ScrollDown,
            MouseEventKind::ScrollUp,
            MouseEventKind::ScrollDown,
        ] {
            app.handle_mouse_event(MouseEvent {
                kind,
                column: 10,
                row: 5,
                modifiers: KeyModifiers::empty(),
            });
            let frame = render_and_snap(&app, &mut terminal);
            assert!(!frame.contains("(overscroll"), "w={width}: {frame}");
            assert!(
                last_row_pink_cells(&terminal) >= 3,
                "status line stays pinned after {kind:?} (w={width}): {frame}"
            );
        }
    }
}
