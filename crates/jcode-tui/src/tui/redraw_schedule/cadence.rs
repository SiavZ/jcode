// Purpose: Compute the tick interval from focus, pending work, performance policy and visible animation.
// Invariants: Cap decorative frames separately, protect input latency and slow passive or hidden clients.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/todo_completion_flash.rs
// └── crates/jcode-tui/src/tui/window_visibility.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/redraw_schedule_debug.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/deep_idle_redraw.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial/animation_cadence.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/redraw_cadence.rs
// └── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
use super::*;

pub(super) fn fps_to_duration(fps: u32) -> Duration {
    Duration::from_millis((1000 / fps.max(1)) as u64)
}

/// Frame rate cap for the purely decorative idle animation.
///
/// Measured on a real session (`scripts/sweep_animation_fps.py`), the cost is
/// linear in frame rate while the perceived motion is not:
///
/// | fps | CPU over idle baseline |
/// |-----|------------------------|
/// | 60  | 0.224 cores            |
/// | 30  | 0.104 cores            |
/// | 20  | 0.080 cores            |
///
/// Each animation frame is a coarse glyph change in a 3x3 subpixel grid, so 30fps
/// already saturates what a terminal can express, and halving the frame rate
/// halves the cost of a decoration that exists to look pleasant while idle.
/// Burning a fifth of a core on it is not a good trade on a laptop.
///
/// This caps only the decorative animation. Functional motion (status spinners,
/// scroll/tail-follow catch-up, streaming output) keeps the configured
/// `animation_fps`, because there smoothness is the feature. Users who
/// explicitly configure a *lower* `animation_fps` still get their value.
const DECORATIVE_ANIMATION_FPS_CAP: u32 = 30;

/// Cadence for the decorative idle animation: the configured animation rate,
/// capped by [`DECORATIVE_ANIMATION_FPS_CAP`].
fn decorative_animation_interval(policy: &crate::perf::TuiPerfPolicy) -> Duration {
    fps_to_duration(policy.animation_fps.min(DECORATIVE_ANIMATION_FPS_CAP))
}

/// Chrome that is text-only and changes on a human timescale: the status notice,
/// the learn hint, and the notification line.
///
/// None of these animate. They appear on an event (which already forces an
/// immediate repaint) and disappear on a multi-second timer, so the loop only
/// needs a tick fast enough to retire them promptly. Treating them as "live"
/// used to pull the whole client to the animation cadence: a single 3s notice
/// meant ~180 full frames of ~10ms each, all to redraw the same glyphs, and
/// every keystroke in that window queued behind one of those frames. A notice
/// that keeps re-arming (a syncing swarm plan, for instance) held a client there
/// indefinitely, which is what made a freshly spawned session feel laggy.
fn static_text_chrome_active(state: &dyn TuiState) -> bool {
    state.status_notice().is_some() || state.learn_hint().is_some() || state.has_notification()
}

/// How long after a keystroke the decorative animation stays out of the way.
///
/// Long enough to cover a continuous typing burst, short enough that the
/// animation resumes smoothly as soon as the user pauses, so a draft left in the
/// composer does not permanently downgrade the animation.
const COMPOSING_ANIMATION_BACKOFF: Duration = Duration::from_millis(600);

/// Whether the user is actively typing right now.
///
/// A non-empty composer alone is not enough: a draft can sit there for minutes,
/// and downgrading the animation for all of it would be a visible regression for
/// no latency benefit.
fn actively_composing(state: &dyn TuiState) -> bool {
    !state.input().is_empty()
        && state
            .time_since_user_interaction()
            .is_some_and(|since| since < COMPOSING_ANIMATION_BACKOFF)
}

/// Tick cadence for the current state, with both the performance policy and
/// "is the decorative animation actually on screen" stated explicitly.
///
/// `animation_on_screen` exists because the renderer can drop the animation
/// after the scheduler has decided the screen wants one (full-screen overlay, or
/// a terminal too short to reserve donut rows). Pacing the loop at animation FPS
/// in that case costs a full frame per tick and paints nothing; see
/// [`idle_donut_paces_redraws`].
pub(crate) fn redraw_interval_with_policy_and_animation(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
    animation_on_screen: bool,
) -> Duration {
    let interval = redraw_interval_focused_policy(state, policy, animation_on_screen);
    if state.client_focused() || state.copy_selection_edge_autoscroll_active() {
        interval
    } else {
        interval.max(unfocused_redraw_min(state))
    }
}

/// Fastest tick for an unfocused client. A scroll animation keeps
/// [`REDRAW_UNFOCUSED_MIN`]. Text that is still being revealed is batched at
/// [`REDRAW_UNFOCUSED_STREAM`], so a visible tiled pane still shows live output. A background turn that is only thinking or
/// running a tool has nothing but a spinner and timer to move, so it ticks at
/// the passive liveness rate: measured 10 full frames/s per such session before.
fn unfocused_redraw_min(state: &dyn TuiState) -> Duration {
    if crate::tui::window_visibility::hidden(state.client_focused()) {
        REDRAW_HIDDEN.max(REDRAW_PASSIVE_LIVENESS)
    } else if state.has_pending_mouse_scroll_animation() {
        REDRAW_UNFOCUSED_MIN
    } else if state.stream_reveal_pending() {
        REDRAW_UNFOCUSED_STREAM
    } else {
        REDRAW_PASSIVE_LIVENESS
    }
}

fn redraw_interval_focused_policy(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
    animation_on_screen: bool,
) -> Duration {
    let animation_interval = fps_to_duration(policy.animation_fps);
    let fast_interval = fps_to_duration(policy.redraw_fps);

    // Preview receivers have no independent event-loop notification. Poll
    // promptly until drained, regardless of decorative-animation policy.
    if session_picker_preview_redraw_active(state) {
        return Duration::from_millis(16);
    }

    // A retained/collapsing reasoning trace used to need animation cadence here;
    // anchored traces are static transcript messages now. The tail-follow
    // catch-up slide still needs smooth frames and must skip the deep-idle
    // short-circuits below.
    if ui::tail_catchup_active() {
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => fast_interval,
            _ => animation_interval,
        };
    }

    // A held drag scrolls a line per tick: pace the tick, not the fps.
    if state.copy_selection_edge_autoscroll_active() {
        return REDRAW_COPY_AUTOSCROLL;
    }

    // While the terminal is backgrounded (FocusLost), an idle session has nothing
    // worth a fast tick: decorative animations are paused and the run loop only
    // repaints throttled idle frames. Use the slow deep-idle interval so the
    // event loop sleeps instead of spinning on shared-server bus chatter. Sessions
    // with live output keep a responsive cadence below.
    if !state.client_focused()
        && !state.is_processing()
        && state.streaming_text().is_empty()
        && !state.has_pending_mouse_scroll_animation()
        && !state.copy_selection_edge_autoscroll_active()
        && !state.remote_startup_phase_active()
        && !rate_limit_countdown_redraw_active(state)
        && crate::build::read_build_progress().is_none()
    {
        return REDRAW_DEEP_IDLE;
    }

    let deep_idle = deep_idle_dormant(state);

    if deep_idle
        && !state.is_processing()
        && state.streaming_text().is_empty()
        && !state.has_pending_mouse_scroll_animation()
        && !state.copy_selection_edge_autoscroll_active()
        && !state.remote_startup_phase_active()
        && !rate_limit_countdown_redraw_active(state)
        && !cache_cold_countdown_redraw_active(state)
        && state.openai_reset_hint().is_none()
        && crate::build::read_build_progress().is_none()
        && !swarm_spinner_redraw_active(state)
        && !session_picker_spinner_redraw_active(state)
        && !todo_completion_age_redraw_active(state)
    {
        if state.client_focused()
            && let Some(rem) = ui::todo_completion_flash::age_update_remaining(state.now_millis())
            && rem < REDRAW_DEEP_IDLE
        {
            return rem.max(REDRAW_IDLE);
        }
        return REDRAW_DEEP_IDLE;
    }

    if idle_donut_paces_redraws(state, policy, animation_on_screen) {
        // While the user is actively typing, the input line matters and the
        // decoration does not. A 60fps donut means a keystroke can land behind an
        // in-flight animation frame, so typing into a fresh session felt sluggish
        // exactly when responsiveness is most visible. Keep animating (the donut
        // still moves, just slower) at a cadence that leaves the loop free for
        // keystrokes, and return to full smoothness as soon as typing pauses.
        if actively_composing(state) {
            return REDRAW_IDLE;
        }
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => fast_interval,
            // Decorative only: capped, because the cost is linear in frame rate
            // and the perceived smoothness is not. See
            // `DECORATIVE_ANIMATION_FPS_CAP`.
            _ => decorative_animation_interval(policy),
        };
    }

    if full_frame_status_animation_active_with_policy(state, policy) {
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => REDRAW_IDLE,
            _ => fast_interval,
        };
    }

    if primary_status_spinner_needs_full_redraw_with_policy(state, policy) {
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => REDRAW_IDLE,
            _ => fast_interval,
        };
    }

    // Swarm status spinners animate at a fixed 12.5 fps off the wall clock.
    // Streaming/scroll branches below already repaint faster than this, but
    // both the quiet-coordinator case and the processing-without-streaming
    // case (which otherwise idles at the 1s passive-liveness cadence) need
    // this to keep agent spinners smooth while the swarm works.
    if (swarm_spinner_redraw_active(state) || session_picker_spinner_redraw_active(state))
        && state.streaming_text().is_empty()
        && !state.has_pending_mouse_scroll_animation()
    {
        return match policy.tier {
            // Minimal tier drops decorative animation; a liveness-rate tick
            // still advances the glyph so agents never look frozen.
            crate::perf::PerformanceTier::Minimal => REDRAW_PASSIVE_LIVENESS,
            _ => REDRAW_SWARM_SPINNER,
        };
    }

    if !state.has_pending_mouse_scroll_animation()
        && state.streaming_text().is_empty()
        && (state.is_processing() || rate_limit_countdown_redraw_active(state))
    {
        return REDRAW_PASSIVE_LIVENESS;
    }

    // Streamed text is on screen but fully revealed while the turn continues
    // (thinking or running a tool after emitting text). New deltas wake the
    // loop themselves, so ticks only need to keep the status spinner and timer
    // alive. Measured on a live client: this state held 66 full frames/s with
    // zero changed cells, about 0.2 cores per waiting session.
    if state.is_processing()
        && !state.streaming_text().is_empty()
        && !state.stream_reveal_pending()
        && !state.has_pending_mouse_scroll_animation()
        && !state.copy_selection_edge_autoscroll_active()
        && !rate_limit_countdown_redraw_active(state)
    {
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => REDRAW_IDLE,
            _ => REDRAW_STATIC_STREAM,
        };
    }

    if state.is_processing()
        || !state.streaming_text().is_empty()
        || state.has_pending_mouse_scroll_animation()
        || state.copy_selection_edge_autoscroll_active()
        || rate_limit_countdown_redraw_active(state)
    {
        return match policy.tier {
            crate::perf::PerformanceTier::Minimal => REDRAW_IDLE,
            _ => fast_interval,
        };
    }

    // Static text chrome only needs a tick fast enough to retire it, never the
    // animation cadence. Keep this below the animated branches above so live
    // output still wins.
    if static_text_chrome_active(state) {
        return REDRAW_IDLE;
    }

    if state.remote_startup_phase_active() {
        return REDRAW_REMOTE_STARTUP;
    }

    if deep_idle {
        REDRAW_DEEP_IDLE
    } else {
        REDRAW_IDLE
    }
}

/// Policy-only cadence: what the schedule would be if the decorative animation
/// were on screen.
///
/// This is the right entry point for reasoning about (and testing) the cadence
/// *policy* without depending on renderer state. The live loop must use
/// [`redraw_interval`], which additionally accounts for the animation having
/// been dropped by layout.
///
/// Only tests call this today (the run loop needs the live variant), hence the
/// allow: it documents the policy/liveness split rather than being dead weight.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn redraw_interval_with_policy(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
) -> Duration {
    redraw_interval_with_policy_and_animation(state, policy, true)
}

pub(crate) fn redraw_interval(state: &dyn TuiState) -> Duration {
    let policy = crate::perf::tui_policy();
    redraw_interval_with_policy_and_animation(state, &policy, animation_on_screen_now())
}
