// Purpose: Decide which visible activity requires a full frame or an idle animation update.
// Invariants: Evaluate current activity separately from the last recorded reason and avoid unnecessary unfocused animation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/reasons.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/tests.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/todo_completion_flash.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// └── crates/jcode-tui/src/tui/window_visibility.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/app/redraw_schedule_debug.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/tests.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/chrome_rows.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/deep_idle_redraw.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial/animation_cadence.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/redraw_cadence.rs
// └── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
//! Redraw scheduling: how often the TUI repaints, and whether a periodic tick
//! needs a frame at all.
//!
//! Split out of `tui/mod.rs` so the policy that decides "repaint now, and how
//! fast" lives in one readable place. Two questions are answered here:
//!
//! - [`redraw_interval`]: the tick cadence for the current app state, from a
//!   5s deep-idle crawl up to the configured animation FPS.
//! - [`periodic_redraw_required`]: whether a tick should actually draw. The
//!   `_excluding_idle_animation` variant lets the run loop separate "real state
//!   changed" from "only the decorative animation advanced", so the latter is
//!   served by an animation-only partial repaint instead of a full frame.

use super::*;

pub(crate) const REDRAW_IDLE: Duration = Duration::from_millis(250);
pub(crate) const REDRAW_DEEP_IDLE: Duration = Duration::from_millis(5000);
pub(crate) const REDRAW_REMOTE_STARTUP: Duration = Duration::from_millis(1000);
pub(crate) const REDRAW_PASSIVE_LIVENESS: Duration = Duration::from_millis(1000);
/// Tick cadence while a drag-held edge autoscroll runs (one line per tick).
pub(crate) const REDRAW_COPY_AUTOSCROLL: Duration = Duration::from_millis(30);
pub(crate) const REDRAW_DEEP_IDLE_AFTER: Duration = Duration::from_secs(30);
/// Tick cadence while a turn is live but its streamed text is fully revealed.
/// Matches the status spinner glyph cadence so the spinner stays smooth.
pub(crate) const REDRAW_STATIC_STREAM: Duration = Duration::from_millis(80);
/// Fastest tick for a client whose terminal is not focused. Nobody is looking
/// closely at a background pane, but agent swarms keep a dozen of them
/// streaming at once, so full-rate repaints there are pure battery cost.
pub(crate) const REDRAW_UNFOCUSED_MIN: Duration = Duration::from_millis(100);
/// Text batching rate for an unfocused client that is streaming a reply. Each
/// batch is a full frame, so this is the expensive part of a mirrored working
/// window: at 100ms it measured 10 full frames/s and about 9% of a core. The
/// spinner does not depend on this rate, it is repainted as a single cell on
/// its own 80ms clock (see `status_spinner_only_symbol`).
pub(crate) const REDRAW_UNFOCUSED_STREAM: Duration = Duration::from_millis(250);
/// Tick and text batching rate for an unfocused client whose window is known
/// to be out of sight (see `window_visibility`). Nothing it paints is seen, so
/// it only keeps its state current for the moment it is shown again.
pub(crate) const REDRAW_HIDDEN: Duration = Duration::from_secs(1);

/// How long an unfocused client leaves the server socket alone between text
/// batches.
pub(crate) fn unfocused_event_hold(focused: bool) -> Duration {
    if crate::tui::window_visibility::hidden(focused) {
        REDRAW_HIDDEN
    } else {
        REDRAW_UNFOCUSED_STREAM
    }
}

/// Whether this session has been left alone long enough to be treated as
/// dormant (deep idle): no stream activity *and* no user interaction for
/// [`REDRAW_DEEP_IDLE_AFTER`].
///
/// `time_since_activity()` alone is not a dormancy signal. It reports
/// "already past the deep-idle threshold" for any non-empty transcript that
/// has never streamed in this process (see `TuiState::time_since_activity`),
/// which is correct for a restored historical session but also matches a
/// brand-new session the moment onboarding leaves its "here are a few things
/// to try" notice. The user is sitting right there, actively pressing keys,
/// while every deep-idle consumer (donut gate, tick cadence, periodic-redraw
/// short-circuit) treats the session as abandoned. That is how the decorative
/// animation ended up never running on the screen it was built for.
///
/// A recent keystroke/mouse/paste is direct evidence the session is not
/// dormant, so it must hold deep idle off for the same window.
fn deep_idle_dormant(state: &dyn TuiState) -> bool {
    let stream_dormant = state
        .time_since_activity()
        .map(|d| d >= REDRAW_DEEP_IDLE_AFTER)
        .unwrap_or(false);
    let user_dormant = state
        .time_since_user_interaction()
        .map(|d| d >= REDRAW_DEEP_IDLE_AFTER)
        // No interaction recorded yet: a fresh client that has never been
        // touched. Fall back to the stream/app clock alone, as before.
        .unwrap_or(true);
    stream_dormant && user_dormant
}

fn idle_donut_active_with_policy(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
) -> bool {
    if state.remote_startup_phase_active() {
        return false;
    }

    // Decorative animations are purely visual; never spin them while the terminal
    // window/tab is backgrounded. A swarm of unfocused sessions would otherwise
    // each render a full-screen 3D scene at animation FPS, saturating every core.
    if !state.client_focused() {
        return false;
    }

    // The onboarding welcome screen is static (no decorative animation), so it
    // does not need to keep the animation loop running.
    if state.onboarding_welcome_active() {
        return false;
    }

    // The idle donut is decorative.  Leaving many dormant tabs/sessions open
    // should not keep every TUI repainting forever, especially when those tabs
    // are hidden behind a terminal multiplexer or kitty single-instance window.
    if deep_idle_dormant(state) {
        return false;
    }

    policy.enable_decorative_animations
        && crate::config::config().display.idle_animation
        && policy.tier.idle_animation_enabled()
        && !has_started_conversation(state)
        && !state.is_processing()
        && state.streaming_text().is_empty()
        && state.queued_messages().is_empty()
}

/// Whether the transcript contains any real conversation yet (a user prompt or
/// an assistant/tool/reasoning reply). A fresh screen that only holds
/// non-conversational notices (e.g. the "run /login when you're ready" system
/// message left after onboarding is declined) is still "idle", so the decorative
/// donut should keep spinning until the user actually starts chatting.
fn has_started_conversation(state: &dyn TuiState) -> bool {
    state
        .display_messages()
        .iter()
        .any(|m| matches!(m.role.as_str(), "user" | "assistant" | "tool" | "reasoning"))
}

/// Whether the decorative animation is actually *on screen*, which is what the
/// redraw cadence must be paced by.
///
/// [`idle_donut_active`] answers a different question: "does this screen want a
/// donut?". The renderer uses that to lay out donut rows, and the two answers
/// can differ, because layout can drop the animation after the fact:
///
/// * `ui::draw_inner` returns early for full-screen overlays (`/resume` picker,
///   help, changelog, model status, login/account pickers) long before the donut
///   chunk is laid out.
/// * The donut reservation shrinks as the composer grows, and on a short
///   terminal it reaches zero rows.
///
/// In both cases nothing animates, yet the loop still ticked at `animation_fps`.
/// Because no animated rectangle was published, the cheap animation-only repaint
/// stood down (`no_animation_area`) and *every* tick became a full frame.
/// Measured on a live client freshly spawned onto the `/resume` picker: 63 full
/// `terminal.draw` calls per second, each changing 0 of 7680 cells, on a screen
/// a terminal emulator confirmed was completely static. Keystrokes competed with
/// 60 useless full frames a second, which is the reported lag.
///
/// `animation_on_screen` is passed in rather than read from the renderer's
/// global slot so this stays a pure function of stated inputs: the callers that
/// pace the live loop supply [`ui::last_idle_animation_area`], while tests can
/// state the premise directly. Deriving it from what the renderer actually
/// published (rather than re-deriving layout rules here) means a new overlay or
/// layout tweak cannot reintroduce the wasted loop.
///
/// The renderer must never consult this when deciding whether to draw the donut:
/// that would be self-referential, and "nothing published last frame" would
/// prevent a donut forever.
fn idle_donut_paces_redraws(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
    animation_on_screen: bool,
) -> bool {
    animation_on_screen && idle_donut_active_with_policy(state, policy)
}

/// Whether the renderer published animated rows on its last frame.
///
/// The live default for `animation_on_screen`. A brand-new client has published
/// nothing yet, and its first frame is drawn on demand rather than on the
/// animation cadence, so starting from `false` costs at most one tick of
/// smoothness and never blocks the animation from starting.
fn animation_on_screen_now() -> bool {
    ui::last_idle_animation_area().is_some()
}

mod reasons;
pub(crate) use reasons::last_full_frame_redraw_reason;
use reasons::record_full_frame_redraw_reason;

/// The reason a full frame is required *right now*, or `None` when nothing is
/// live.
///
/// [`last_full_frame_redraw_reason`] is sticky: it keeps reporting a notice that
/// has long since expired, which makes "why is this client repainting at 60fps"
/// impossible to diagnose from `draw-stats`. This evaluates the predicates
/// against current state instead.
pub(crate) fn current_full_frame_redraw_reason(state: &dyn TuiState) -> Option<&'static str> {
    let policy = crate::perf::tui_policy();
    if session_picker_preview_redraw_active(state) {
        return Some("session_picker_preview");
    }
    if full_frame_status_animation_active_with_policy(state, &policy) {
        return Some("status_animation");
    }
    if swarm_spinner_redraw_active(state) {
        return Some("swarm_spinner");
    }
    if session_picker_spinner_redraw_active(state) {
        return Some("session_picker_spinner");
    }
    live_activity_redraw_reason(state)
}

pub(crate) fn idle_donut_active(state: &dyn TuiState) -> bool {
    let policy = crate::perf::tui_policy();
    idle_donut_active_with_policy(state, &policy)
}

fn rate_limit_countdown_redraw_active(state: &dyn TuiState) -> bool {
    state
        .rate_limit_remaining()
        .map(|remaining| remaining <= Duration::from_secs(60))
        .unwrap_or(false)
}

/// The notification line shows a live prompt-cache indicator (`⏳ cache Ns`
/// while warm in the final minute, `🧊 cache cold` once expired). Both states
/// emerge long after the 30s deep-idle cutoff, so without a dedicated wakeup
/// the idle loop never repaints to reveal them. Keep redrawing whenever the
/// cache is within the last-minute countdown window or has just gone cold so
/// the warning actually appears before the next prompt.
fn cache_cold_countdown_redraw_active(state: &dyn TuiState) -> bool {
    if state.is_processing() {
        return false;
    }
    state
        .cache_ttl_status()
        .map(|info| info.expiry_notification_active())
        .unwrap_or(false)
}

fn full_frame_status_animation_active_with_policy(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
) -> bool {
    if !policy.enable_decorative_animations {
        return false;
    }

    // These animations are rendered as part of the full status line, not by the
    // spinner-only cell renderer in app/run_shell.rs, so they need the normal
    // active redraw loop while visible.
    rate_limit_countdown_redraw_active(state)
        || crate::build::read_build_progress().is_some()
        || ui::todo_completion_flash::active(state.now_millis())
}

fn primary_status_spinner_fast_path_available_with_policy(
    state: &dyn TuiState,
    _policy: &crate::perf::TuiPerfPolicy,
) -> bool {
    // The single-cell spinner fast path is available in every performance tier,
    // including Minimal/SSH/WSL where decorative animations are off. Keep these
    // conditions in sync with `app::run_shell::status_spinner_only_symbol`, which
    // is what actually gates the spinner-only tick in the run loop.
    state.is_processing()
        && app::status_uses_primary_spinner(&state.status())
        && state.streaming_text().is_empty()
        && !state.centered_mode()
        && !state.has_pending_mouse_scroll_animation()
        && !state.remote_startup_phase_active()
}

fn primary_status_spinner_needs_full_redraw_with_policy(
    state: &dyn TuiState,
    policy: &crate::perf::TuiPerfPolicy,
) -> bool {
    // The primary spinner only needs the more expensive full-redraw cadence when
    // the cheap single-cell fast path cannot run (e.g. centered composer). When
    // the fast path is available we keep full redraws at the slow passive-liveness
    // rate and let the one-cell renderer animate the spinner.
    state.is_processing()
        && app::status_uses_primary_spinner(&state.status())
        && state.streaming_text().is_empty()
        && !primary_status_spinner_fast_path_available_with_policy(state, policy)
}

/// Redraw cadence while an inline swarm or session-picker spinner is active.
/// This matches the glyph's wall-clock cadence and the primary status spinner:
/// faster wastes unchanged frames, while slower makes the motion visibly step.
pub(crate) const REDRAW_SWARM_SPINNER: Duration =
    Duration::from_millis(jcode_tui_render::swarm_gallery::STRIP_SPINNER_FRAME_MS);

/// Whether the swarm strip (above the status line) or the SwarmStatus dock
/// widget is currently animating a status spinner for an active agent.
///
/// Both surfaces derive the spinner glyph from the wall clock, but managed
/// agents keep running long after the coordinator session itself goes quiet.
/// Without a dedicated wakeup the idle loop stops repainting (deep idle stops
/// it entirely) and the spinner freezes, only twitching when a bus update
/// happens to arrive. Unfocused clients skip this so backgrounded windows do
/// not burn CPU animating a glyph nobody can see; terminal statuses render
/// fixed glyphs and need no animation frames.
fn todo_completion_age_redraw_active(state: &dyn TuiState) -> bool {
    state.client_focused() && ui::todo_completion_flash::age_update_due(state.now_millis())
}

fn swarm_spinner_redraw_active(state: &dyn TuiState) -> bool {
    state.client_focused()
        && (state.has_live_todo_worker()
            || state
                .inline_swarm_members()
                .iter()
                .any(|m| jcode_tui_render::swarm_gallery::is_active_status(&m.status)))
}

/// Whether the open `/resume` picker is showing at least one running session.
/// The picker uses the same 8 fps spinner cells as the swarm strip, so it needs
/// an explicit wakeup even when the session underneath the overlay is idle.
fn session_picker_spinner_redraw_active(state: &dyn TuiState) -> bool {
    state.client_focused()
        && state.session_picker_overlay().is_some_and(|picker| {
            picker
                .try_borrow()
                .is_ok_and(|picker| picker.has_visible_running_sessions())
        })
}

/// Preview completions are functional updates, not decorative animation. Poll
/// only while focused, including Minimal policy and deep idle.
fn session_picker_preview_redraw_active(state: &dyn TuiState) -> bool {
    state.client_focused()
        && state.session_picker_overlay().is_some_and(|picker| {
            picker
                .try_borrow()
                .is_ok_and(|picker| picker.has_pending_preview_work())
        })
}

mod cadence;
#[cfg(test)]
pub(crate) use cadence::redraw_interval_with_policy_and_animation;
pub(crate) use cadence::{redraw_interval, redraw_interval_with_policy};

pub(crate) fn periodic_redraw_required(state: &dyn TuiState) -> bool {
    periodic_redraw_required_inner(state, true)
}

/// Same as [`periodic_redraw_required`] but ignoring the decorative idle
/// animation. The run loop uses this to tell "real state changed, draw a full
/// frame" apart from "only the animation advanced", which it repaints with an
/// animation-only partial update instead of a full frame.
pub(crate) fn periodic_redraw_required_excluding_idle_animation(state: &dyn TuiState) -> bool {
    periodic_redraw_required_inner(state, false)
}

fn periodic_redraw_required_inner(state: &dyn TuiState, include_idle_animation: bool) -> bool {
    let policy = crate::perf::tui_policy();

    if session_picker_preview_redraw_active(state) {
        record_full_frame_redraw_reason("session_picker_preview");
        return true;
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
        return false;
    }

    let animation_paces_redraws =
        idle_donut_paces_redraws(state, &policy, animation_on_screen_now());
    if include_idle_animation && animation_paces_redraws {
        return true;
    }

    if full_frame_status_animation_active_with_policy(state, &policy) {
        record_full_frame_redraw_reason("status_animation");
        return true;
    }

    if swarm_spinner_redraw_active(state) {
        record_full_frame_redraw_reason("swarm_spinner");
        return true;
    }

    if session_picker_spinner_redraw_active(state) {
        record_full_frame_redraw_reason("session_picker_spinner");
        return true;
    }

    if todo_completion_age_redraw_active(state) {
        record_full_frame_redraw_reason("todo_completion_age");
        return true;
    }

    if let Some(reason) = live_activity_redraw_reason(state) {
        record_full_frame_redraw_reason(reason);
        return true;
    }

    false
}

/// Why a tick needs a full frame beyond the decorative animation, or `None`
/// when nothing else is live.
///
/// Named rather than a bare boolean chain so `draw-stats` can report the exact
/// predicate keeping the animation on the expensive full-frame path. Without
/// this, diagnosing "the animation ticks are still doing full renders" means
/// bisecting a ten-term `||`.
fn live_activity_redraw_reason(state: &dyn TuiState) -> Option<&'static str> {
    if state.is_processing() {
        return Some("processing");
    }
    if !state.streaming_text().is_empty() {
        return Some("streaming");
    }
    if ui::tail_catchup_active() {
        return Some("tail_catchup");
    }
    if state.status_notice().is_some() {
        return Some("status_notice");
    }
    if state.learn_hint().is_some() {
        return Some("learn_hint");
    }
    if state.has_pending_mouse_scroll_animation() {
        return Some("mouse_scroll_animation");
    }
    if state.copy_selection_edge_autoscroll_active() {
        return Some("copy_autoscroll");
    }
    if state.has_notification() {
        return Some("notification");
    }
    if rate_limit_countdown_redraw_active(state) {
        return Some("rate_limit_countdown");
    }
    if state.remote_startup_phase_active() {
        return Some("remote_startup");
    }
    None
}

#[cfg(test)]
mod tests;
