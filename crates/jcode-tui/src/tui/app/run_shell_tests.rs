// Purpose: Check timer cadence, spinner eligibility, command palette guards and retained buffer copies.
// Invariants: Keep non-status cells intact and compare sparse, dense and resized updates with a full copy.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/run_shell_tests.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_animation_repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/retention_tests.rs
// ├── external: ratatui [test]
// └── external: tokio [test]
use super::*;
use ratatui::style::Color;

#[path = "run_shell/retention_tests.rs"]
mod retention_tests;

#[tokio::test]
async fn redraw_timer_waits_one_period_and_skips_missed_ticks() {
    let mut timer = redraw_timer(Duration::from_millis(250));
    assert!(
        tokio::time::timeout(Duration::from_millis(20), timer.tick())
            .await
            .is_err(),
        "the first redraw tick must not fire immediately"
    );
    assert_eq!(
        timer.missed_tick_behavior(),
        tokio::time::MissedTickBehavior::Skip
    );
}

fn assert_duration_close(actual: Duration, expected: Duration) {
    let actual_ms = actual.as_millis() as i128;
    let expected_ms = expected.as_millis() as i128;
    assert!(
        (actual_ms - expected_ms).abs() <= 1,
        "expected {actual:?} to be within 1ms of {expected:?}"
    );
}

#[test]
fn status_spinner_fast_path_uses_status_elapsed_clock() {
    let full_status_elapsed = 0.0;
    let app_lifetime_elapsed = 0.24;

    let full_status_symbol =
        jcode_tui_style::theme::activity_indicator(full_status_elapsed, STATUS_SPINNER_FPS, true);
    let old_app_lifetime_symbol =
        jcode_tui_style::theme::activity_indicator(app_lifetime_elapsed, STATUS_SPINNER_FPS, true);
    let fast_path_symbol = jcode_tui_style::theme::activity_indicator(
        status_spinner_elapsed_for_sources(Some(full_status_elapsed)),
        STATUS_SPINNER_FPS,
        true,
    );

    assert_ne!(
        old_app_lifetime_symbol, full_status_symbol,
        "the app lifetime clock can be on a different spinner frame than the status clock"
    );
    assert_eq!(fast_path_symbol, full_status_symbol);
}

#[test]
fn primary_spinner_statuses_are_explicit() {
    assert!(status_uses_primary_spinner(&ProcessingStatus::Sending));
    assert!(status_uses_primary_spinner(&ProcessingStatus::Streaming));
    assert!(status_uses_primary_spinner(&ProcessingStatus::RunningTool(
        "bash".to_string()
    )));
    assert!(!status_uses_primary_spinner(&ProcessingStatus::Idle));
    assert!(!status_uses_primary_spinner(
        &ProcessingStatus::WaitingForNetwork {
            listener: "network".to_string(),
        }
    ));
}

#[test]
fn slash_command_palette_suspends_spinner_fast_path() {
    assert!(is_slash_command_input("/"));
    assert!(is_slash_command_input("  /help"));
    assert!(!is_slash_command_input("normal prompt"));
}

/// The palette predicate must short-circuit on the input prefix so hot
/// paths never build the suggestion list for ordinary prompts.
#[test]
fn palette_visibility_checks_the_cheap_prefix_before_building_suggestions() {
    let mut suggestions_built = false;
    assert!(!slash_command_palette_may_be_visible("hello", || {
        suggestions_built = true;
        true
    }));
    assert!(
        !suggestions_built,
        "non-slash input must not pay for the suggestion list"
    );

    assert!(slash_command_palette_may_be_visible("/", || true));
    assert!(!slash_command_palette_may_be_visible("/", || false));
}

/// The bug this pins: on a fresh idle screen (donut spinning), pressing `/`
/// opens the command palette, which floats over the animation rows. Full
/// frames painted the palette, then the very next animation-only repaint
/// reset those rows and erased it, so the menu blinked in and out at the
/// chrome full-frame cadence (~4 Hz), captured frame-by-frame from a live
/// tester PTY. While the palette may be visible, animation ticks must take
/// the full-frame path, which re-renders the overlay.
#[test]
fn the_animation_only_path_refuses_to_run_while_the_command_palette_is_up() {
    let clean_idle_frame = IdleAnimationFastPathInputs {
        has_previous_frame: true,
        animation_active: true,
        has_animation_area: true,
        force_full_redraw: false,
        force_full_repaint: false,
        composer_changed: false,
        command_palette_visible: false,
    };
    assert_eq!(
        idle_animation_fast_path_blocked_reason(&clean_idle_frame),
        None,
        "a clean idle frame must keep the cheap path available"
    );

    let palette_open = IdleAnimationFastPathInputs {
        command_palette_visible: true,
        ..clean_idle_frame
    };
    assert_eq!(
        idle_animation_fast_path_blocked_reason(&palette_open),
        Some("command_palette_visible"),
        "an open palette must force full frames so the overlay survives"
    );

    // A keystroke that both changes the composer and opens the palette
    // reports the keystroke: it is the more urgent of the two reasons.
    let typing_into_palette = IdleAnimationFastPathInputs {
        composer_changed: true,
        command_palette_visible: true,
        ..clean_idle_frame
    };
    assert_eq!(
        idle_animation_fast_path_blocked_reason(&typing_into_palette),
        Some("input_changed"),
    );
}

#[test]
fn status_spinner_reset_targets_next_frame_boundary() {
    assert_duration_close(
        status_spinner_delay_until_next_frame(0.0),
        STATUS_SPINNER_ONLY_INTERVAL,
    );
    assert_duration_close(
        status_spinner_delay_until_next_frame(0.040),
        Duration::from_millis(40),
    );
    assert_duration_close(
        status_spinner_delay_until_next_frame(1.0),
        Duration::from_millis(40),
    );
    assert_duration_close(
        status_spinner_delay_until_next_frame(f32::NAN),
        STATUS_SPINNER_ONLY_INTERVAL,
    );
}

#[test]
fn status_spinner_partial_mutates_only_status_cell() {
    let area = Rect::new(0, 0, 8, 2);
    let mut buffer = Buffer::empty(area);
    buffer.set_string(0, 0, "abcdefgh", Style::default().fg(Color::White));
    buffer.set_string(0, 1, "ABCDEFGH", Style::default().fg(Color::Blue));
    buffer
        .cell_mut((2, 1))
        .expect("status cell")
        .set_symbol("⠋");
    let before = buffer.clone();

    let status_area = Rect::new(2, 1, 6, 1);
    assert!(render_status_spinner_into_buffer(&buffer, status_area, "⠙"));
    render_status_spinner_into_buffer_mut(&mut buffer, status_area, "⠙");

    for y in 0..2 {
        for x in 0..8 {
            if (x, y) == (2, 1) {
                assert_eq!(buffer.cell((x, y)).unwrap().symbol(), "⠙");
                assert_eq!(
                    buffer.cell((x, y)).unwrap().fg,
                    jcode_tui_style::theme::ai_color()
                );
            } else {
                assert_eq!(buffer.cell((x, y)), before.cell((x, y)));
            }
        }
    }
}

#[test]
fn status_spinner_partial_does_not_overwrite_slash_palette_cell() {
    let area = Rect::new(0, 0, 12, 1);
    let mut buffer = Buffer::empty(area);
    buffer.set_string(0, 0, "/help  show help", Style::default().fg(Color::Yellow));

    assert!(
        !render_status_spinner_into_buffer(&buffer, area, "⠙"),
        "late overlays own the status cell until the next full frame"
    );
}

#[test]
fn presented_animation_frame_requires_reseeding() {
    let animation_area = Rect::new(0, 1, 10, 2);
    let mut renderer = StatusSpinnerRenderer {
        seeded_animation_area: Some(animation_area),
        ..Default::default()
    };
    let backend = ratatui::backend::TestBackend::new(10, 3);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");

    renderer.swap_after_animation_frame(&mut terminal);

    assert_eq!(renderer.seeded_animation_area, None);
}

#[test]
fn idle_animation_repaint_preserves_cells_outside_animation_after_swap() {
    let area = Rect::new(0, 0, 20, 4);
    let animation_area = Rect::new(0, 3, 20, 1);
    let mut previous_frame = Buffer::empty(area);
    previous_frame.set_string(0, 0, "transcript", Style::default());
    previous_frame.set_string(0, 2, "> composer", Style::default());
    let mut renderer = StatusSpinnerRenderer::default();
    let backend = ratatui::backend::TestBackend::new(area.width, area.height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");

    for _ in 0..3 {
        let working = terminal.current_buffer_mut();
        if renderer.seeded_animation_area == Some(animation_area) {
            copy_cells_in(&previous_frame, working, animation_area);
        } else {
            working.clone_from(&previous_frame);
            renderer.seeded_animation_area = Some(animation_area);
        }

        assert_eq!(working[(0, 0)].symbol(), "t");
        assert_eq!(working[(0, 2)].symbol(), ">");

        renderer.swap_after_animation_frame(&mut terminal);
    }
}

#[test]
fn retained_frame_update_matches_a_full_copy_for_sparse_dense_and_resized_frames() {
    for old_area in [Rect::new(0, 0, 8, 4), Rect::new(3, 2, 7, 3)] {
        for new_area in [old_area, Rect::new(0, 0, 10, 2), Rect::new(0, 0, 0, 0)] {
            for reported_updates in [0, 1, 8, 100] {
                let mut previous = Buffer::empty(old_area);
                let mut rendered = Buffer::empty(new_area);
                for (i, cell) in rendered.content.iter_mut().enumerate() {
                    cell.set_symbol(["a", "日", "e\u{301}", "👩‍💻"][i % 4]);
                    cell.set_fg(if i % 2 == 0 { Color::Red } else { Color::Cyan });
                    cell.set_bg(Color::Blue);
                    cell.skip = i % 3 == 0;
                }
                let capacity = previous.content.capacity();
                let storage = previous.content.as_ptr();
                update_retained_frame(&mut previous, &rendered, reported_updates);
                assert_eq!(previous, rendered);
                if old_area == new_area {
                    assert_eq!(previous.content.as_ptr(), storage);
                    assert_eq!(previous.content.capacity(), capacity);
                }
            }
        }
    }
}

#[test]
fn sparse_retained_frame_keeps_unchanged_heap_backed_symbols() {
    let mut cell = ratatui::buffer::Cell::EMPTY;
    cell.set_symbol(&format!("a{}", "\u{301}".repeat(32)));
    let source = Buffer::filled(Rect::new(0, 0, 8, 4), cell);
    let mut previous = source.clone();
    let symbol = previous.content[0].symbol().as_ptr();
    let mut rendered = source;
    rendered.content[1].set_fg(Color::Red);
    update_retained_frame(&mut previous, &rendered, 1);
    assert_eq!(previous, rendered);
    assert_eq!(previous.content[0].symbol().as_ptr(), symbol);
}

#[test]
#[ignore = "manual retained-frame copy timing probe"]
fn retained_frame_copy_probe() {
    use std::hint::black_box;
    let area = Rect::new(0, 0, 140, 45);
    let mut source = Buffer::empty(area);
    for (i, cell) in source.content.iter_mut().enumerate() {
        if i % 3 != 0 {
            cell.set_symbol(if i % 7 == 0 { "日" } else { "x" });
            cell.set_fg(Color::Cyan);
        }
    }
    let frames = 500;
    let mut target = source.clone();
    let started = Instant::now();
    for frame in 0..frames {
        source.content[frame % area.area() as usize].set_fg(if frame % 2 == 0 {
            Color::Red
        } else {
            Color::Blue
        });
        target.content.clone_from(black_box(&source.content));
        black_box(&target);
    }
    let full_time = started.elapsed();
    target.content.clone_from(&source.content);
    let started = Instant::now();
    for frame in 0..frames {
        source.content[frame % area.area() as usize].set_fg(if frame % 2 == 0 {
            Color::Yellow
        } else {
            Color::Green
        });
        update_retained_frame(&mut target, black_box(&source), 1);
        black_box(&target);
    }
    let selective_time = started.elapsed();
    assert_eq!(target, source);
    eprintln!(
        "retained frame copy: {frames} frames, full {full_time:?} ({} copied cells), selective {selective_time:?} ({frames} copied cells)",
        frames * area.area() as usize
    );
}
