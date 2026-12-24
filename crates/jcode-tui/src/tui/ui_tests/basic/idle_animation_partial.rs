// Purpose: Check that repainting only the animated rows matches a full frame and does no layout work, and hold the animation fixtures.
// Invariants: Animation tests pin the full performance tier and restore the animation environment after each test.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/idle_animation_repaint.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial/animation_cadence.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── external: ratatui [test]
// Invariants for the idle-animation partial repaint fast path.
//
// On an idle screen the decorative animation is the only moving element, yet
// the run loop used to render a whole frame per animation tick (~50ms median
// on an 8-core laptop, dominated by transcript/header/composer work producing
// byte-identical cells). The fast path repaints only the animation rows over
// the previous frame, so these tests pin the two properties it depends on:
//
// 1. `ui::draw` publishes the animated rectangle when (and only when) the
//    animation actually rendered, so the loop never patches stale rows.
// 2. A partial repaint of those rows reproduces the same cells a full frame
//    would have produced, so the shortcut is visually indistinguishable.

use ratatui::Terminal;
use ratatui::backend::TestBackend;

/// Pin the performance tier before reading any redraw policy.
///
/// `redraw_interval` and `periodic_redraw_required` consult
/// `perf::tui_policy()`, and the auto-detected tier depends on host load: under a
/// parallel cargo build the host can look Reduced/Minimal, where the decorative
/// animation is legitimately disabled. `pin_full_profile_for_tests` is
/// first-initialization-wins, so a test that reads the policy without pinning
/// inherits whatever another test happened to establish. That is exactly how these
/// tests flaked once in a full parallel suite while passing in isolation.
fn pin_full_tier() {
    crate::perf::pin_full_profile_for_tests();
}

/// RAII guard enabling `display.idle_animation` for one test.
///
/// The decorative idle donut is opt-in since 17e075fb2 flipped the config
/// default to `false`, but these tests exist to pin the donut's redraw
/// cadence and partial-repaint machinery, which only run when the feature is
/// on. Holds the shared test-env lock for its lifetime so the env mutation
/// cannot leak into tests that expect the default-off behavior. Acquire this
/// guard *before* any render-state lock, matching the env-then-render order
/// the app tests use.
struct IdleAnimationEnvGuard {
    _env: std::sync::MutexGuard<'static, ()>,
}

impl IdleAnimationEnvGuard {
    fn enable() -> Self {
        let env = crate::storage::lock_test_env();
        crate::env::set_var("JCODE_IDLE_ANIMATION", "1");
        // The config cache throttles env re-checks; flush it so this test
        // observes the override immediately rather than a sibling's state.
        crate::config::invalidate_config_cache();
        Self { _env: env }
    }
}

impl Drop for IdleAnimationEnvGuard {
    fn drop(&mut self) {
        crate::env::remove_var("JCODE_IDLE_ANIMATION");
        crate::config::invalidate_config_cache();
    }
}

fn idle_animation_state(anim_elapsed: f32) -> TestState {
    TestState {
        anim_elapsed,
        // Empty transcript + Idle status is what `idle_donut_active` treats as
        // an idle screen, which is when the animation renders.
        ..Default::default()
    }
}

fn render_full(state: &TestState, width: u16, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, state))
        .expect("full frame");
    terminal
}

#[test]
fn draw_publishes_the_animated_rows_only_when_the_animation_rendered() {
    pin_full_tier();
    let _idle_animation = IdleAnimationEnvGuard::enable();
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();

    let idle = idle_animation_state(1.0);
    let terminal = render_full(&idle, 100, 40);
    let area = crate::tui::ui::last_idle_animation_area()
        .expect("an idle screen must publish the animated rectangle");
    let frame_area = *terminal.backend().buffer().area();
    assert!(area.width >= 4 && area.height >= 2, "degenerate area {area:?}");
    assert!(
        area.right() <= frame_area.right() && area.bottom() <= frame_area.bottom(),
        "animated rows {area:?} escaped the frame {frame_area:?}"
    );

    // A screen with a real conversation has no decorative animation, so the
    // fast path must be disabled rather than patching whatever rows the
    // previous idle frame animated.
    let busy = TestState {
        display_messages: vec![DisplayMessage::user("hello".to_string())],
        ..Default::default()
    };
    let _ = render_full(&busy, 100, 40);
    assert_eq!(
        crate::tui::ui::last_idle_animation_area(),
        None,
        "a conversation screen must not advertise animated rows"
    );
}

#[test]
fn partial_repaint_matches_a_full_frame_at_the_same_animation_time() {
    pin_full_tier();
    let _idle_animation = IdleAnimationEnvGuard::enable();
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();

    // Frame 1: full render at t0, which is what the run loop keeps around.
    let first = render_full(&idle_animation_state(1.0), 100, 40);
    let area = crate::tui::ui::last_idle_animation_area().expect("animated rectangle");
    let mut patched = first.backend().buffer().clone();

    // Frame 2: the reference full render at t1.
    let second = render_full(&idle_animation_state(1.5), 100, 40);
    let expected = second.backend().buffer();

    // The fast path: reuse frame 1 and repaint only the animated rows at t1.
    crate::tui::ui::render_idle_animation_into(&mut patched, area, 1.5);

    assert_eq!(
        patched.area, expected.area,
        "partial repaint changed the frame geometry"
    );
    let mismatches: Vec<_> = patched
        .content
        .iter()
        .zip(expected.content.iter())
        .enumerate()
        .filter(|(_, (left, right))| left != right)
        .map(|(idx, (l, r))| {
            (
                idx as u16 % patched.area.width,
                idx as u16 / patched.area.width,
                l.symbol().to_string(),
                r.symbol().to_string(),
            )
        })
        .collect();
    assert!(
        mismatches.is_empty(),
        "partial repaint diverged from a full frame at {} cells: {:?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
}

#[test]
fn advancing_the_animation_actually_changes_the_animated_rows() {
    pin_full_tier();
    let _idle_animation = IdleAnimationEnvGuard::enable();
    // Guards against the partial-repaint test passing vacuously: if the
    // animation were static, "matches a full frame" would be trivially true and
    // the fast path could silently freeze the animation.
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();

    let first = render_full(&idle_animation_state(1.0), 100, 40);
    let area = crate::tui::ui::last_idle_animation_area().expect("animated rectangle");
    let before = first.backend().buffer().clone();
    let mut after = before.clone();
    crate::tui::ui::render_idle_animation_into(&mut after, area, 1.5);

    assert_ne!(
        before.content, after.content,
        "the animation must visibly advance between ticks"
    );

    // And it must stay inside its own rows: everything outside is reused, so a
    // stray write would corrupt the transcript/composer.
    for y in 0..before.area.height {
        for x in 0..before.area.width {
            if area.contains((x, y).into()) {
                continue;
            }
            assert_eq!(
                before[(x, y)],
                after[(x, y)],
                "partial repaint wrote outside the animated rows at ({x}, {y})"
            );
        }
    }
}

#[test]
fn partial_repaint_does_no_layout_or_transcript_work() {
    pin_full_tier();
    let _idle_animation = IdleAnimationEnvGuard::enable();
    // The savings come entirely from skipping the frame pipeline, so assert that
    // structurally rather than by timing (which varies by build profile): a full
    // frame republishes layout/viewport bookkeeping, a partial repaint must
    // touch none of it and must not resize or relayout anything.
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();

    let state = idle_animation_state(1.0);
    let terminal = render_full(&state, 100, 40);
    let area = crate::tui::ui::last_idle_animation_area().expect("animated rectangle");
    let layout_before = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    let status_before = crate::tui::ui::last_status_area().expect("status area");
    let mut buffer = terminal.backend().buffer().clone();

    crate::tui::ui::render_idle_animation_into(&mut buffer, area, 1.5);

    assert_eq!(
        crate::tui::ui::last_idle_animation_area(),
        Some(area),
        "a partial repaint must not disturb the published animation rectangle"
    );
    assert_eq!(
        crate::tui::ui::last_status_area(),
        Some(status_before),
        "a partial repaint must not re-run status layout"
    );
    let layout_after = crate::tui::ui::last_layout_snapshot().expect("layout snapshot");
    assert_eq!(
        layout_after.messages_area, layout_before.messages_area,
        "a partial repaint must not re-run transcript layout"
    );
    assert_eq!(
        layout_after.input_area, layout_before.input_area,
        "a partial repaint must not re-run composer layout"
    );
}

#[test]
fn published_rectangle_round_trips_through_the_shared_slot() {
    // Publishing must be an exact round trip, including the "no animation"
    // state, or the fast path would patch the wrong rows.
    let _lock = viewport_snapshot_test_lock();

    for area in [
        ratatui::layout::Rect::new(0, 0, 4, 2),
        ratatui::layout::Rect::new(7, 26, 94, 14),
        ratatui::layout::Rect::new(u16::MAX - 1, u16::MAX - 1, 1, 1),
    ] {
        crate::tui::ui::record_idle_animation_area(Some(area));
        assert_eq!(crate::tui::ui::last_idle_animation_area(), Some(area));
    }

    crate::tui::ui::record_idle_animation_area(None);
    assert_eq!(crate::tui::ui::last_idle_animation_area(), None);
}

/// The optimized animation-only repaint must be byte-identical to the naive
/// "clone the whole previous frame, then re-render the animation over it"
/// version, for every tick in a sequence.
///
/// The optimization is a correctness risk, not just a speed change: it stops
/// copying the cells outside the animated rectangle, betting that they are
/// already correct. If that bet is ever wrong the user sees stale glyphs, which
/// is exactly the kind of bug a single-frame render test cannot catch. So this
/// simulates the real sequence (seed once, then copy only the animated rows on
/// later ticks) and compares against a full clone every tick.
///
/// Why it matters: the naive version copied the whole screen twice per tick,
/// ~920k cell copies a second at 60fps on a 160x48 terminal to update ~2200
/// cells. Measured on a real session, the animation cost 0.257 CPU cores over an
/// idle client and nearly doubled keystroke latency.
#[test]
fn copying_only_the_animated_rows_matches_cloning_the_whole_frame() {
    use ratatui::layout::Rect;

    pin_full_tier();
    let _idle_animation = IdleAnimationEnvGuard::enable();
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();

    for (width, height) in [(160u16, 48u16), (100, 40), (80, 24)] {
        let idle = idle_animation_state(1.0);
        let terminal = render_full(&idle, width, height);
        let base = terminal.backend().buffer().clone();
        let area = crate::tui::ui::last_idle_animation_area()
            .unwrap_or_else(|| panic!("no animated rows at {width}x{height}"));

        // `optimized` mirrors the real path: one full seed, then per-tick copies
        // of just the animated rectangle. `naive` re-clones everything each tick.
        let mut optimized = base.clone();
        let mut naive;
        let mut seeded = false;

        for step in 0..8 {
            let elapsed = 1.0 + step as f32 * 0.05;

            if seeded {
                // Call the real production helper, not a local reimplementation.
                // A hand-rolled copy here would pass even if `copy_cells_in`
                // were wrong, which defeats the point of the comparison.
                crate::tui::app::idle_animation_repaint::copy_cells_in(
                    &base,
                    &mut optimized,
                    area,
                );
            } else {
                optimized = base.clone();
                seeded = true;
            }
            crate::tui::ui::render_idle_animation_into(&mut optimized, area, elapsed);

            naive = base.clone();
            crate::tui::ui::render_idle_animation_into(&mut naive, area, elapsed);

            assert_eq!(
                optimized, naive,
                "at {width}x{height} tick {step}: copying only the animated rows \
                 diverged from a full clone, so the optimization would leave \
                 stale cells on screen"
            );
        }

        // A degenerate rectangle must not panic or write outside the buffer.
        let mut edge = base.clone();
        crate::tui::ui::render_idle_animation_into(
            &mut edge,
            Rect::new(area.x, area.y, 0, 0),
            1.0,
        );
        assert_eq!(
            edge, base,
            "an empty animation rectangle must leave the frame untouched"
        );
    }
}


/// `copy_cells_in` is what makes the animation-only repaint cheap: it copies just
/// the animated rectangle instead of cloning the whole screen. Its correctness
/// cannot be observed through the animation, because the animation overwrites
/// every cell it copies, so a broken copy still produces a correct frame there.
/// (Verified: injecting an off-by-one into the copy did not fail the
/// frame-comparison test.)
///
/// So exercise the copy directly: it must reproduce the source rectangle exactly
/// and touch nothing outside it. That second half is the real risk, since the
/// whole optimization rests on cells outside the rectangle staying untouched.
#[test]
fn copy_cells_in_copies_exactly_the_rectangle_and_nothing_else() {
    // Pure buffer math, but take the render lock anyway: every other test in this
    // file holds it, and an unlocked test here would be the one place a future
    // edit could touch shared render state without serializing.
    let _lock = viewport_snapshot_test_lock();

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    let full = Rect::new(0, 0, 24, 10);
    // Two distinguishable buffers: every cell encodes its own coordinates, so a
    // copy that is off by one row or column is visible rather than plausible.
    let mut src = Buffer::empty(full);
    let mut dst = Buffer::empty(full);
    for y in 0..full.height {
        for x in 0..full.width {
            src[(x, y)].set_symbol(&format!("s{}", (x + y) % 10));
            dst[(x, y)].set_symbol(&format!("d{}", (x + y) % 10));
        }
    }
    let before = dst.clone();

    let area = Rect::new(3, 2, 8, 4);
    crate::tui::app::idle_animation_repaint::copy_cells_in(&src, &mut dst, area);

    for y in 0..full.height {
        for x in 0..full.width {
            let inside = x >= area.left() && x < area.right() && y >= area.top() && y < area.bottom();
            let expected = if inside { &src[(x, y)] } else { &before[(x, y)] };
            assert_eq!(
                &dst[(x, y)], expected,
                "cell ({x},{y}) {} the copied rectangle {area:?} is wrong: the \
                 animation-only repaint relies on copying exactly this region",
                if inside { "inside" } else { "outside" }
            );
        }
    }

    // Degenerate and out-of-bounds rectangles must be no-ops, not panics: the
    // published animation area is recomputed per frame and can be empty.
    let mut untouched = before.clone();
    crate::tui::app::idle_animation_repaint::copy_cells_in(
        &src,
        &mut untouched,
        Rect::new(3, 2, 0, 0),
    );
    assert_eq!(untouched, before, "an empty rectangle must copy nothing");

    crate::tui::app::idle_animation_repaint::copy_cells_in(
        &src,
        &mut untouched,
        Rect::new(100, 100, 5, 5),
    );
    assert_eq!(
        untouched, before,
        "a rectangle outside the buffer must copy nothing and must not panic"
    );
}

include!("idle_animation_partial/animation_cadence.rs");
