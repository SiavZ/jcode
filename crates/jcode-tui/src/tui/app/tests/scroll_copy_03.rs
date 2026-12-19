// Purpose: Inspect top and bottom positions, previews and terminal repair after simulated native scrolling.
// Invariants: Keep the scrolled viewport stable and distinguish soft cell repaint from hard backend clearing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/grouped_dm_badge.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/reasoning_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_notches.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// └── external: ratatui [test]
#[test]
fn test_scroll_render_bottom() {
    let _render_lock = scroll_render_test_lock();
    let (app, mut terminal) = create_scroll_test_app(80, 15, 1, 20);
    let text = render_and_snap(&app, &mut terminal);

    // At bottom (scroll_offset=0), filler content should be visible.
    assert!(
        text.contains("stretch content"),
        "expected filler content at bottom position"
    );
    // Should have scroll indicator or prompt preview since content extends above viewport.
    // The prompt preview (N›) renders on top of the ↑ indicator, so check for either.
    assert!(
        text.contains('↑') || text.contains('›'),
        "expected ↑ indicator or prompt preview when content extends above viewport"
    );
}

#[test]
fn test_scroll_render_scrolled_up() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 8);
    // The ↓ overflow counter is only rendered when the native scrollbar is off;
    // with the native scrollbar visible the scrollbar thumb replaces it (see
    // test_chat_native_scrollbar_hides_scroll_counters). Exercise the legacy
    // counter path this test was written for.
    app.chat_native_scrollbar = false;

    // Seed scroll metrics, then enter paused/scrolled mode via the real key path.
    let _ = render_and_snap(&app, &mut terminal);
    let (up_code, up_mods) = scroll_up_key(&app);
    app.handle_key(up_code, up_mods).unwrap();

    assert!(app.auto_scroll_paused, "scroll-up should pause auto-follow");

    let text_scrolled = render_and_snap(&app, &mut terminal);

    assert!(
        text_scrolled.contains('↓'),
        "expected ↓ indicator when paused above bottom"
    );
}

#[test]
fn test_prompt_preview_reserves_rows_without_overwriting_visible_history() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "This is a deliberately long prompt preview that should wrap into two preview rows at the top of the viewport".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
        DisplayMessage {
            role: "assistant".to_string(),
            content: App::build_scroll_test_content(0, 20, None),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(40, 8);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    let text = render_and_snap(&app, &mut terminal);

    assert!(
        text.contains("1›"),
        "expected sticky prompt preview, got:\n{}",
        text
    );
    assert!(
        text.contains("..."),
        "expected two-line preview truncation, got:\n{}",
        text
    );
    let visible_history = text.lines().skip(2).collect::<Vec<_>>().join(" ");
    let normalized_history = visible_history
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        normalized_history.contains("Intro line 20 - quick brown fox jumps over the lazy dog."),
        "latest visible content should remain visible below preview, got:\n{}",
        text
    );
}

#[test]
fn test_scroll_top_does_not_snap_to_bottom() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 24);

    // Top position in paused mode (absolute offset from top).
    app.scroll_offset = 0;
    app.auto_scroll_paused = true;
    let text_top = render_and_snap(&app, &mut terminal);

    // Bottom position (auto-follow mode).
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    let text_bottom = render_and_snap(&app, &mut terminal);

    assert_ne!(
        text_top, text_bottom,
        "top viewport should differ from bottom viewport"
    );
    assert!(
        text_top.contains("Intro line 01"),
        "top viewport should include earliest content"
    );
}

#[test]
fn test_scroll_content_shifts() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 12);

    // Render at bottom
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    let text_bottom = render_and_snap(&app, &mut terminal);

    // Render scrolled up (absolute line 10 from top)
    app.scroll_offset = 10;
    app.auto_scroll_paused = true;
    let text_scrolled = render_and_snap(&app, &mut terminal);

    assert_ne!(
        text_bottom, text_scrolled,
        "content should change when scrolled"
    );
}

#[test]
fn test_scroll_render_with_mermaid() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 2, 10);

    // Render at several positions without crashing.
    for (offset, paused) in [(0, false), (5, true), (10, true), (20, true), (50, true)] {
        app.scroll_offset = offset;
        app.auto_scroll_paused = paused;
        terminal
            .draw(|f| crate::tui::ui::draw(f, &app))
            .unwrap_or_else(|e| panic!("draw failed at scroll_offset={}: {}", offset, e));
    }
}

#[test]
fn test_scroll_visual_debug_frame() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 1, 10);

    crate::tui::visual_debug::enable();

    // Render at bottom, verify frame capture works
    app.scroll_offset = 0;
    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("draw at offset=0 failed");

    let frame = crate::tui::visual_debug::latest_frame();
    assert!(frame.is_some(), "visual debug frame should be captured");

    // Render at scroll_offset=10, verify no panic
    app.scroll_offset = 10;
    app.auto_scroll_paused = true;
    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("draw at offset=10 failed");

    // Note: latest_frame() is global and may be overwritten by parallel tests,
    // so we only verify the frame capture mechanism works, not exact values.
    let frame = crate::tui::visual_debug::latest_frame();
    assert!(
        frame.is_some(),
        "frame should still be available after second draw"
    );

    crate::tui::visual_debug::disable();
}

#[test]
fn test_full_redraw_clears_out_of_band_backend_artifacts_after_native_scroll_like_mutation() {
    let _lock = scroll_render_test_lock();

    let (mut app, mut terminal) = create_scroll_test_app(60, 12, 0, 24);
    app.auto_scroll_paused = true;
    app.scroll_offset = 6;
    let clean = render_and_snap(&app, &mut terminal);

    let width = terminal.backend().buffer().area.width;
    let ghost = ratatui::buffer::Buffer::with_lines([
        "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ",
    ]);
    let updates = ghost
        .content()
        .iter()
        .enumerate()
        .map(|(idx, cell)| ((idx as u16) % width, (idx as u16) / width, cell));
    terminal
        .backend_mut()
        .draw(updates)
        .expect("inject backend artifact");

    let stale = buffer_to_text(&terminal);
    assert!(
        stale.contains("ZZZZ"),
        "expected injected backend artifact before redraw, got:\n{stale}"
    );

    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("normal redraw after backend mutation");
    let still_stale = buffer_to_text(&terminal);
    assert!(
        still_stale.contains("ZZZZ"),
        "without a forced full redraw, ratatui diffing should leave the injected artifact in place"
    );

    app.request_full_redraw();
    assert!(app.force_full_redraw, "full redraw flag should be armed");
    terminal.clear().expect("test backend clear should succeed");
    app.force_full_redraw = false;
    terminal
        .draw(|f| crate::tui::ui::draw(f, &app))
        .expect("forced full redraw should succeed");
    let repaired = buffer_to_text(&terminal);
    assert_eq!(
        repaired, clean,
        "forced full redraw should restore the expected frame and remove stale backend artifacts"
    );
}

#[test]
fn test_scroll_key_then_render() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 40);

    // Render at bottom first (populates LAST_MAX_SCROLL)
    let _text_before = render_and_snap(&app, &mut terminal);

    let (up_code, up_mods) = scroll_up_key(&app);

    // Scroll up three times (9 lines total)
    for _ in 0..3 {
        app.handle_key(up_code.clone(), up_mods).unwrap();
    }
    assert!(app.auto_scroll_paused);
    assert!(app.scroll_offset > 0);

    // Render again - verifies scroll_offset produces a valid frame without panic.
    // Note: LAST_MAX_SCROLL is a process-wide global that parallel tests
    // can overwrite at any time, so we only check that rendering succeeds
    // and that scroll state is correct - not that the rendered text differs,
    // since the global can clamp scroll_offset to 0 during render.
    let _text_after = render_and_snap(&app, &mut terminal);
}

/// Regression for the wide-emoji "ghost" artifact (ratatui issue #2357): when
/// the chat view actually scrolls, `scroll_up`/`scroll_down` must arm a forced
/// full repaint so the next frame re-emits every cell. Ratatui's diff does not
/// re-emit the trailing cell after a wide grapheme when its symbol is
/// unchanged, so incremental-only diffs leave stale characters on kitty/foot.
///
/// Regression for issue #404: the repaint must be the soft buffer-invalidation
/// kind (`force_full_repaint`), not the hard `terminal.clear()` kind
/// (`force_full_redraw`). The ED2 Clear-All escape wiped kitty image
/// placeholder cells before the frame was redrawn, which flickered on every
/// scroll tick in terminals that repaint image cells non-atomically.
#[test]
fn scroll_arms_force_full_repaint_to_clear_wide_grapheme_ghosts() {
    let _render_lock = scroll_render_test_lock();
    let (mut app, mut terminal) = create_scroll_test_app(80, 25, 1, 60);

    // Render at bottom first so LAST_MAX_SCROLL is populated and there is room
    // to actually move the viewport upward.
    let _ = render_and_snap(&app, &mut terminal);

    let (up_code, up_mods) = scroll_up_key(&app);

    app.force_full_redraw = false;
    app.force_full_repaint = false;
    app.handle_key(up_code.clone(), up_mods).unwrap();

    // The scroll moved the viewport, so a clean repaint must be armed.
    assert!(app.auto_scroll_paused, "scroll up should pause auto-scroll");
    assert!(app.scroll_offset > 0, "scroll up should move the viewport");
    assert!(
        app.force_full_repaint,
        "a viewport-moving scroll must arm force_full_repaint to clear ghosts"
    );
    assert!(
        !app.force_full_redraw,
        "scroll must not arm the hard-clear path: terminal.clear() flickers \
         around kitty image placeholders (issue #404)"
    );

    // Scrolling back down to the bottom should likewise arm a full repaint.
    let (down_code, down_mods) = scroll_down_key(&app);
    let mut armed_on_down = false;
    let mut hard_cleared_on_down = false;
    for _ in 0..80 {
        app.force_full_redraw = false;
        app.force_full_repaint = false;
        let moved = app.handle_key(down_code.clone(), down_mods).is_ok();
        let _ = moved;
        if app.force_full_repaint {
            armed_on_down = true;
        }
        if app.force_full_redraw {
            hard_cleared_on_down = true;
        }
        if !app.auto_scroll_paused {
            break;
        }
    }
    assert!(
        armed_on_down,
        "a viewport-moving downward scroll must also arm force_full_repaint"
    );
    assert!(
        !hard_cleared_on_down,
        "downward scroll must not arm the hard-clear path (issue #404)"
    );
}

/// Routing for `draw_full` (issue #404): scrolling requests the soft
/// buffer-invalidation repaint, screen-corruption recovery requests the hard
/// `terminal.clear()` path, and a pending hard clear supersedes a soft one.
#[test]
fn full_frame_invalidation_routes_hard_clear_over_soft_repaint() {
    use crate::tui::app::run_shell::{FullFrameInvalidation, full_frame_invalidation};

    assert_eq!(
        full_frame_invalidation(false, false),
        FullFrameInvalidation::None
    );
    assert_eq!(
        full_frame_invalidation(false, true),
        FullFrameInvalidation::SoftRepaint
    );
    assert_eq!(
        full_frame_invalidation(true, false),
        FullFrameInvalidation::HardClear
    );
    assert_eq!(
        full_frame_invalidation(true, true),
        FullFrameInvalidation::HardClear,
        "native-scroll/corruption recovery must not be downgraded by a \
         concurrently armed scroll repaint"
    );
}

/// Regression for issue #404: the scroll-driven full repaint must re-emit
/// every cell purely through ratatui's diff, without a backend clear. This
/// re-renders an identical frame after mutating the backend out-of-band; only
/// a diff that re-emits all cells can repair the artifact, and no
/// `terminal.clear()` / `Backend::clear` call is involved.
///
/// Renders a fixed closure (not the full app UI) so process-wide globals
/// mutated by parallel tests cannot change the frame between draws. The app
/// wiring for this path is covered by
/// `scroll_arms_force_full_repaint_to_clear_wide_grapheme_ghosts` and
/// `full_frame_invalidation_routes_hard_clear_over_soft_repaint`.
#[test]
fn soft_full_repaint_re_emits_all_cells_without_backend_clear() {
    let backend = ratatui::backend::TestBackend::new(60, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let render = |f: &mut ratatui::Frame| {
        let area = f.area();
        for y in 0..area.height {
            f.render_widget(
                ratatui::widgets::Paragraph::new(format!("stable line {y:02} with emoji ✅")),
                ratatui::layout::Rect::new(0, y, area.width, 1),
            );
        }
    };

    terminal.draw(render).expect("initial draw");
    let clean = buffer_to_text(&terminal);
    assert!(clean.contains("stable line 00"), "sanity: content rendered");

    // Simulate stale screen content (e.g. a wide-grapheme ghost) directly in
    // the backend, invisible to ratatui's buffers. Keep the artifact on
    // single-width cells: ratatui's diff intentionally skips the trailing cell
    // of a standard wide grapheme (re-printing the wide char covers it on real
    // terminals), and TestBackend does not emulate that coverage.
    let ghost = ratatui::buffer::Buffer::with_lines(["ZZZZZZZZZZZZZZZZZZZZZZZZZZ"]);
    let width = terminal.backend().buffer().area.width;
    let updates = ghost
        .content()
        .iter()
        .enumerate()
        .map(|(idx, cell)| ((idx as u16) % width, (idx as u16) / width, cell));
    terminal
        .backend_mut()
        .draw(updates)
        .expect("inject backend artifact");

    // An ordinary diffed redraw of the identical frame emits nothing and
    // leaves the artifact behind.
    terminal
        .draw(render)
        .expect("normal redraw after backend mutation");
    assert!(
        buffer_to_text(&terminal).contains("ZZZZ"),
        "plain diff of an identical frame should not repaint the artifact"
    );

    // The soft repaint invalidates ratatui's previous buffer so the next diff
    // re-emits every cell. No Backend::clear / ED2 escape is issued.
    crate::tui::app::run_shell::invalidate_previous_terminal_buffer(&mut terminal);
    terminal.draw(render).expect("soft full repaint");
    let repaired = buffer_to_text(&terminal);
    assert_eq!(
        repaired, clean,
        "soft full repaint must restore the frame by re-emitting every cell"
    );
}

#[path = "scroll_copy_03/grouped_dm_badge.rs"]
mod grouped_dm_badge;

#[cfg(test)]
#[path = "../tests_input_scroll.rs"]
mod input_scroll_tests;

#[path = "scroll_copy_03_additional_tests.rs"]
mod additional_test_scroll_ctrl_k_j_offset;

#[path = "scroll_copy_03/history_anchors.rs"]
mod history_anchors;
#[path = "scroll_copy_03/reasoning_scroll.rs"]
mod reasoning_scroll;
#[path = "scroll_copy_03/scroll_momentum.rs"]
mod scroll_momentum;
#[path = "scroll_copy_03/scroll_notches.rs"]
mod scroll_notches;
#[path = "scroll_copy_03/transcript_overlays.rs"]
mod transcript_overlays;
