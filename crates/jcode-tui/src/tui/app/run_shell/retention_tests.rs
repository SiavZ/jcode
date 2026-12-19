// Purpose: Check composer invalidation, resize, cell eligibility and retained buffers across animation frames.
// Invariants: Reject wide continuations and skipped cells and keep the comparative benchmark opt-in.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/run_shell/retention_tests.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// └── external: ratatui [test]
use super::*;
/// The regression that made the animation lag: an idle screen almost always
/// has some slow-moving chrome up (notification line, status notice, cache
/// countdown). If that chrome wins every tick, the animation runs at full
/// frame cost. It must instead get a full frame only at its own cadence,
/// with the animation frames in between served cheaply.
/// The animation-only path reuses the previous full frame for everything
/// outside the decorative rows, so it can never show a newer input line. It
/// must therefore refuse to run while the composer differs from what the last
/// full frame drew.
///
/// Without this, a keystroke's redraw request was "satisfied" by an animation
/// frame that did not contain the character, and the glyph waited for a later
/// full frame. Measured against a live client, typing echoed to the terminal
/// in ~7ms but only reached the screen ~500ms later; with the guard the same
/// keystroke paints in ~6ms.
///
/// Every existing test missed this because they render single frames and
/// compare pixels: the partial frame is *correct*, it is simply the wrong
/// frame to have drawn, which is only visible across frames over time.
#[test]
fn the_animation_only_path_refuses_to_run_when_the_composer_changed() {
    // Pretend a full frame drew an empty composer.
    // Struct update so a new renderer field cannot break this test.
    let renderer = StatusSpinnerRenderer {
        last_frame: Some(Buffer::empty(Rect::new(0, 0, 10, 3))),
        ..Default::default()
    };

    // Same input: the guard must not object (other predicates may still
    // block, which is why this asserts the reason rather than the outcome).
    assert!(
        !renderer.composer_changed_since_last_full_frame(""),
        "an unchanged composer must not block the cheap path"
    );

    // A keystroke landed. The path cannot render it, so it must be blocked.
    assert!(
        renderer.composer_changed_since_last_full_frame("/"),
        "a typed character must force a full frame"
    );
}

/// Invalidation must clear the remembered input too. A stale value would let
/// the animation-only path run against a frame that no longer exists.
#[test]
fn invalidating_the_renderer_forgets_the_drawn_composer() {
    let mut renderer = StatusSpinnerRenderer {
        last_full_frame_input: "draft".to_string(),
        ..Default::default()
    };
    renderer.invalidate();
    assert!(
        renderer.composer_changed_since_last_full_frame("draft"),
        "after invalidation nothing is known to be drawn, so any composer \
         contents must force a full frame"
    );
}

#[test]
fn partial_frame_retention_matches_presented_cells_across_buffer_swaps() {
    for area in [Rect::new(3, 5, 1, 1), Rect::new(0, 2, 20, 3)] {
        let bounds = Rect::new(0, 0, 20, 8);
        let mut previous = Buffer::empty(bounds);
        previous.set_string(0, 0, "界 header unchanged", Style::default());
        previous.set_string(0, 7, "composer unchanged", Style::default());
        let mut renderer = StatusSpinnerRenderer {
            last_frame: Some(previous),
            ..Default::default()
        };
        let backend = ratatui::backend::TestBackend::new(20, 8);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let storage = renderer.last_frame.as_ref().unwrap().content.as_ptr();
        // Returning to the first glyph catches a stale previous-buffer baseline.
        // More than two frames also exercises both alternating buffer slots.
        for glyph in ["⠋", "⠙", "⠹", "⠸", "⠋", "⠋", "⠙"] {
            let working = terminal.current_buffer_mut();
            working
                .content
                .clone_from(&renderer.last_frame.as_ref().unwrap().content);
            for y in area.top()..area.bottom() {
                for x in area.left()..area.right() {
                    working[(x, y)].set_symbol(glyph).set_fg(Color::Cyan);
                }
            }
            let presented = working.clone();
            terminal.flush().unwrap();
            renderer.remember_partial_frame(terminal.current_buffer_mut(), area);
            terminal.swap_buffers();
            assert_eq!(renderer.last_frame.as_ref().unwrap(), &presented);
            assert_eq!(
                renderer.last_frame.as_ref().unwrap().content.as_ptr(),
                storage
            );
            assert_eq!(terminal.backend().buffer(), &presented);
        }
    }
}

#[test]
fn spinner_retention_survives_resize_and_intervening_full_frame() {
    let backend = ratatui::backend::TestBackend::new(20, 8);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    let mut renderer = StatusSpinnerRenderer::default();
    for (width, height) in [(20, 8), (12, 5), (24, 10)] {
        terminal.backend_mut().resize(width, height);
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        let area = Rect::new(1, height - 1, 1, 1);
        let frame = terminal
            .draw(|frame| {
                let buffer = frame.buffer_mut();
                buffer.set_string(0, 0, "界 header", Style::default());
                render_status_spinner_into_buffer_mut(buffer, area, "⠋");
            })
            .unwrap();
        renderer.last_frame = Some(frame.buffer.clone());
        for glyph in ["⠙", "⠋", "⠋", "⠹", "⠋"] {
            let previous = renderer.last_frame.as_mut().unwrap();
            render_status_spinner_into_buffer_mut(previous, area, glyph);
            assert!(
                terminal
                    .draw_retained_cell((area.x, area.y).into(), previous[(area.x, area.y)].clone())
                    .unwrap()
            );
            assert_eq!(
                terminal.backend().buffer(),
                renderer.last_frame.as_ref().unwrap()
            );
            assert!(
                terminal
                    .current_buffer_mut()
                    .content
                    .iter()
                    .all(|cell| *cell == ratatui::buffer::Cell::EMPTY)
            );
        }
        // A normal frame must diff against the patched baseline, not the old
        // glyph. This deliberately restores a glyph seen before the patch.
        terminal
            .draw(|frame| {
                *frame.buffer_mut() = renderer.last_frame.as_ref().unwrap().clone();
                render_status_spinner_into_buffer_mut(frame.buffer_mut(), area, "⠙");
            })
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(area.x, area.y)].symbol(), "⠙");
    }
}

#[test]
fn retained_cell_rejects_wide_continuation_skipped_and_out_of_bounds() {
    let backend = ratatui::backend::TestBackend::new(12, 3);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            frame.buffer_mut().set_string(0, 0, "界⠋", Style::default());
            frame.buffer_mut()[(3, 0)].set_symbol("s").set_skip(true);
        })
        .unwrap();
    let original = terminal.backend().buffer().clone();
    let mut narrow = ratatui::buffer::Cell::EMPTY;
    narrow.set_symbol("⠙");
    for position in [(0, 0), (1, 0), (3, 0), (12, 0), (0, 3)] {
        assert!(
            !terminal
                .draw_retained_cell(position.into(), narrow.clone())
                .unwrap()
        );
        assert_eq!(terminal.backend().buffer(), &original);
    }
    let mut wide = narrow.clone();
    wide.set_symbol("界");
    assert!(!terminal.draw_retained_cell((2, 0).into(), wide).unwrap());
    narrow.set_skip(true);
    assert!(!terminal.draw_retained_cell((2, 0).into(), narrow).unwrap());
    assert_eq!(terminal.backend().buffer(), &original);
}

#[test]
#[ignore = "comparative retained-frame benchmark, run with --ignored --nocapture"]
fn benchmark_partial_frame_retention() {
    use std::hint::black_box;
    for (width, height) in [(160, 48), (240, 80)] {
        let bounds = Rect::new(0, 0, width, height);
        let animation_area = Rect::new(0, 3, width, 14);
        let spinner_area = Rect::new(2, height - 2, 1, 1);
        let iterations = 200;
        let mut initial = Buffer::empty(bounds);
        initial.set_string(0, 0, "界 unchanged header", Style::default());
        render_status_spinner_into_buffer_mut(&mut initial, spinner_area, "⠋");
        // Exclude one-time animation/config initialization from the comparison.
        let mut warmup = initial.clone();
        crate::tui::ui::render_idle_animation_into(&mut warmup, animation_area, 0.0);
        for animation in [false, true] {
            let mut times = Vec::new();
            let mut baseline_frame = None;
            for optimized in [false, true] {
                let mut renderer = StatusSpinnerRenderer {
                    last_frame: Some(initial.clone()),
                    ..Default::default()
                };
                let backend = ratatui::backend::TestBackend::new(width, height);
                let mut terminal = ratatui::Terminal::new(backend).unwrap();
                terminal
                    .draw(|frame| *frame.buffer_mut() = initial.clone())
                    .unwrap();
                let start = Instant::now();
                for i in 0..iterations {
                    if optimized && !animation {
                        let position = (spinner_area.x, spinner_area.y);
                        let previous = renderer.last_frame.as_mut().unwrap();
                        let mut cell = previous[position].clone();
                        cell.set_symbol(if i % 2 == 0 { "⠙" } else { "⠋" })
                            .set_style(status_spinner_patch_style());
                        assert!(
                            terminal
                                .draw_retained_cell(position.into(), cell.clone())
                                .unwrap()
                        );
                        previous[position] = cell;
                        black_box(previous);
                        continue;
                    }
                    let previous = renderer.last_frame.as_ref().unwrap();
                    let working = terminal.current_buffer_mut();
                    working.content.clone_from(&previous.content);
                    if animation {
                        let elapsed = i as f32 / 30.0;
                        crate::tui::ui::render_idle_animation_into(
                            working,
                            animation_area,
                            elapsed,
                        );
                        if optimized {
                            renderer.remember_partial_frame(working, animation_area);
                        } else {
                            crate::tui::ui::render_idle_animation_into(
                                renderer.last_frame.as_mut().unwrap(),
                                animation_area,
                                elapsed,
                            );
                        }
                    } else {
                        let glyph = if i % 2 == 0 { "⠙" } else { "⠋" };
                        render_status_spinner_into_buffer_mut(working, spinner_area, glyph);
                        renderer.remember_partial_frame(working, spinner_area);
                    }
                    terminal.flush().unwrap();
                    terminal.swap_buffers();
                    black_box(renderer.last_frame.as_ref().unwrap());
                }
                times.push(start.elapsed());
                assert_eq!(
                    terminal.backend().buffer(),
                    renderer.last_frame.as_ref().unwrap()
                );
                if optimized {
                    assert_eq!(renderer.last_frame, baseline_frame);
                } else {
                    baseline_frame = renderer.last_frame;
                }
            }
            eprintln!(
                "partial retention {width}x{height} animation={animation} iterations={iterations} baseline={:?} optimized={:?} speedup={:.2}x",
                times[0],
                times[1],
                times[0].as_secs_f64() / times[1].as_secs_f64()
            );
        }
    }
}
