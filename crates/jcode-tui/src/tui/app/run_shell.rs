// Purpose: Schedule spinner and redraw deadlines, choose full frame invalidation and update retained buffers.
// Invariants: Skip missed timer ticks and prevent partial paints through a visible command palette.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_animation_repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/spinner_ticker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/window_visibility.rs
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/spinner_slash_commands.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/network.rs
// └── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
use super::idle_animation_repaint::{copy_cells_in, idle_animation_partial_repaint_allowed};
#[path = "run_shell_remote_execution.rs"]
mod remote_execution;

use super::spinner_ticker::SpinnerTicker;
use super::*;
mod execution;
mod repaint;
pub(super) use repaint::StatusSpinnerRenderer;

fn report_reload_interaction_gap() {
    let Ok(started) = jcode_env::var("JCODE_RELOAD_GAP_STARTED_MS") else {
        return;
    };
    crate::env::remove_var("JCODE_RELOAD_GAP_STARTED_MS");
    let started_ms = match started.parse::<u128>() {
        Ok(started) => started,
        Err(error) => {
            crate::logging::debug(&format!("Invalid reload interaction timestamp: {error}"));
            return;
        }
    };
    let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
        return;
    };
    let gap_ms = now.as_millis().saturating_sub(started_ms);
    crate::logging::info(&format!(
        "client_reload_interaction_gap_ms={} milestone=first_frame",
        gap_ms
    ));
}
use crate::tui::TuiState;
use ratatui::buffer::Buffer;
const STATUS_SPINNER_FPS: f32 = 12.5;
/// How long the first remote frame waits for the git probe. The probe takes
/// ~20ms on a typical repo and has already been running since app
/// construction, so this mostly costs nothing; it is capped so a pathological
/// repo never delays first paint noticeably.
const FIRST_FRAME_GIT_BUDGET: std::time::Duration = std::time::Duration::from_millis(40);
/// Tick cadence while the reload fast-start transcript is still rendering.
const STARTUP_TRANSCRIPT_POLL: std::time::Duration = std::time::Duration::from_millis(10);
/// Minimum spacing between non-input full frames in the remote loop (~60fps).
const EVENT_REDRAW_MIN_INTERVAL: Duration = Duration::from_millis(16);
pub(super) const STATUS_SPINNER_ONLY_INTERVAL: Duration = Duration::from_millis(80);

/// Keep the spinner/animation snapshot exact without cloning unchanged cells
/// on sparse frames. Ratatui already counted flushed updates, so dense redraws
/// retain the straight vector copy rather than paying another diff scan.
pub(super) fn update_retained_frame(previous: &mut Buffer, rendered: &Buffer, updates: usize) {
    let sparse = previous.area == rendered.area
        && previous.content.len() == rendered.content.len()
        && updates < rendered.content.len() / 4;
    previous.area = rendered.area;
    if sparse {
        for (to, from) in previous.content.iter_mut().zip(&rendered.content) {
            if to != from {
                to.clone_from(from);
            }
        }
    } else {
        previous.content.clone_from(&rendered.content);
    }
}

pub(super) fn redraw_timer(period: Duration) -> tokio::time::Interval {
    let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    // Redraw ticks represent visual liveness, not elapsed simulation steps. An
    // immediate first tick or Burst catch-up after a slow frame only schedules
    // redundant full renders and can lock the UI into a slow-frame loop.
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval
}

pub(crate) fn refresh_preview_redraw_timer(
    state: &dyn TuiState,
    period: &mut Duration,
    interval: &mut tokio::time::Interval,
) {
    let pending = state.client_focused()
        && state.session_picker_overlay().is_some_and(|picker| {
            picker
                .try_borrow()
                .is_ok_and(|picker| picker.has_pending_preview_work())
        });
    if pending {
        let desired = crate::tui::redraw_interval(state);
        if desired < *period {
            *period = desired;
            *interval = redraw_timer(desired);
        }
    }
}

/// Most server events handled in one wakeup while they are being batched.
const SERVER_EVENT_DRAIN_MAX: usize = 256;

/// Whether server events may be read in batches instead of one per wakeup:
/// only for an unfocused client that is mirroring a turn in flight. A focused
/// client, or one with nothing running, reads every event as it arrives.
pub(super) fn hold_server_events_while_unfocused(app: &App) -> bool {
    app.is_processing && !app.client_focused()
}

/// Whether the spinner thread's ticks should service the loop's other
/// deadlines in place of runtime timers.
///
/// The loop runs in `block_on` on the main thread, so arming a runtime timer
/// there unparks the worker that owns the timer driver, and its expiry wakes
/// that worker again. A backtrace of every driver unpark on an unfocused client
/// mirroring a streamed turn showed nothing else: the redraw tick, the server
/// event hold and the redraw deferral, re-armed about eight times a second
/// between them. The spinner thread already wakes the loop every 80ms then, so
/// those deadlines are checked on its ticks and the timers stay unarmed.
///
/// Only for an unfocused client, where being up to half a spinner frame early
/// or late is invisible, and only when the tick period is coarse enough to be
/// kept by 80ms steps.
pub(super) fn spinner_drives_deadlines(
    spinner_available: bool,
    focused: bool,
    redraw_period: Duration,
) -> bool {
    spinner_available && !focused && redraw_period >= STATUS_SPINNER_ONLY_INTERVAL * 2
}

/// Whether a deadline checked on a spinner tick counts as reached. Half a
/// frame of slack rounds to the nearest tick, so a 250ms deadline is met on the
/// third tick (240ms) and not the fourth (320ms).
pub(super) fn deadline_due_on_spinner_tick(
    deadline: tokio::time::Instant,
    now: tokio::time::Instant,
) -> bool {
    now + STATUS_SPINNER_ONLY_INTERVAL / 2 >= deadline
}

/// Spinner cadence. Not a runtime timer: see [`SpinnerTicker`] for why that
/// cost four thread wakeups per frame.
pub(super) fn status_spinner_interval() -> SpinnerTicker {
    SpinnerTicker::new(STATUS_SPINNER_ONLY_INTERVAL, STATUS_SPINNER_ONLY_INTERVAL)
}

pub(super) fn reset_status_spinner_interval(interval: &mut SpinnerTicker, app: &App) {
    interval.reset_after(status_spinner_delay_until_next_frame(
        status_spinner_elapsed(app),
    ));
}

fn status_spinner_elapsed(app: &App) -> f32 {
    status_spinner_elapsed_for_sources(app.elapsed().map(|duration| duration.as_secs_f32()))
}

fn status_spinner_elapsed_for_sources(turn_elapsed: Option<f32>) -> f32 {
    turn_elapsed.unwrap_or(0.0).max(0.0)
}

fn status_spinner_delay_until_next_frame(elapsed: f32) -> Duration {
    if !elapsed.is_finite() {
        return STATUS_SPINNER_ONLY_INTERVAL;
    }

    let frame_secs = STATUS_SPINNER_ONLY_INTERVAL.as_secs_f64();
    let elapsed_secs = f64::from(elapsed.max(0.0));
    let into_frame = elapsed_secs % frame_secs;
    let remaining = if into_frame <= f64::EPSILON {
        frame_secs
    } else {
        frame_secs - into_frame
    };

    Duration::from_secs_f64(remaining.max(0.001))
}

pub(super) fn status_spinner_only_symbol(app: &App) -> Option<&'static str> {
    let policy = crate::perf::tui_policy();
    // The single-cell spinner fast path is intentionally available even when
    // decorative animations are disabled (Minimal tier, SSH, WSL, etc.). It
    // patches exactly one status cell between full redraws, so it stays very
    // cheap while keeping the "thinking/connecting/streaming" spinner feeling
    // responsive instead of choppy at the ~1 Hz passive-liveness redraw rate.
    // When decorative animations are off it advances at the smooth liveness
    // rate; otherwise it uses the full-rate spinner clock.
    // A focused client streams text as full frames fast enough to carry the
    // spinner. An unfocused one batches text slowly, so the spinner needs this
    // path to keep its normal 80ms motion between batches.
    if !app.is_processing
        || (!app.streaming.streaming_text.is_empty() && app.client_focused())
        || app.centered_mode()
        || app.has_pending_mouse_scroll_animation()
        || app.remote_startup_phase_active()
        // Out of sight: park the spinner thread. The slow hidden tick keeps
        // the status row current for when the window is shown again.
        || crate::tui::window_visibility::hidden(app.client_focused())
    {
        return None;
    }

    // Slash suggestions are a late overlay and can cover the recorded status
    // row. Do not let the out-of-band one-cell redraw write through them. Check
    // the cheap prefix first so normal spinner ticks never rebuild suggestions.
    if slash_command_palette_may_be_visible(&app.input, || !app.command_suggestions().is_empty()) {
        return None;
    }

    if status_uses_primary_spinner(&app.status) {
        Some(jcode_tui_style::theme::activity_indicator(
            status_spinner_elapsed(app),
            STATUS_SPINNER_FPS,
            policy.enable_decorative_animations,
        ))
    } else {
        None
    }
}

fn is_slash_command_input(input: &str) -> bool {
    super::has_safe_slash_command_token(input)
}

/// Whether the floating command-suggestion palette may be on screen for the
/// current composer contents.
///
/// The palette is a late overlay (`draw_command_suggestions_overlay`) that
/// floats over the rows directly below the composer without reserving layout
/// height. Partial-repaint fast paths reuse or patch cells from the previous
/// full frame, so they must stand down while the palette is (possibly) up:
/// the one-cell spinner would write through it, and the animation-only repaint
/// resets and redraws the exact rows it floats over on a fresh idle screen.
///
/// `has_suggestions` is lazy so hot paths can check the cheap input prefix
/// first and skip building the suggestion list entirely.
pub(crate) fn slash_command_palette_may_be_visible(
    input: &str,
    has_suggestions: impl FnOnce() -> bool,
) -> bool {
    is_slash_command_input(input) && has_suggestions()
}

/// How the next full frame should invalidate ratatui's diff state, if at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FullFrameInvalidation {
    /// `Terminal::clear()`: an ED2 Clear-All escape plus a full re-emit.
    /// Needed when the real screen diverged from ratatui's model in cells the
    /// next diff may not repaint (native terminal scroll, external commands).
    HardClear,
    /// Sentinel-invalidate the previous buffer: full re-emit with no
    /// intermediate clear escape, so the repaint stays atomic inside the
    /// synchronized update. Used for scroll-driven repaints (issue #404).
    SoftRepaint,
    /// Normal incremental diff.
    None,
}

/// Pure routing for `draw_full`: a hard clear supersedes a soft repaint.
pub(crate) fn full_frame_invalidation(
    force_full_redraw: bool,
    force_full_repaint: bool,
) -> FullFrameInvalidation {
    if force_full_redraw {
        FullFrameInvalidation::HardClear
    } else if force_full_repaint {
        FullFrameInvalidation::SoftRepaint
    } else {
        FullFrameInvalidation::None
    }
}

/// A cell no real frame produces: a Unicode noncharacter symbol with an
/// improbable style, so a diff against it sees every cell as changed.
fn full_repaint_sentinel_cell() -> ratatui::buffer::Cell {
    let mut cell = ratatui::buffer::Cell::EMPTY;
    cell.set_symbol("\u{FDD0}");
    cell.fg = ratatui::style::Color::Rgb(1, 2, 3);
    cell.bg = ratatui::style::Color::Rgb(3, 2, 1);
    cell
}

/// Fill ratatui's "previous" buffer with sentinel cells so the next
/// `Terminal::draw` diff re-emits every cell.
///
/// This is the flicker-free alternative to `Terminal::clear()` for repaints
/// that need full cell coverage (ratatui #2357 wide-grapheme ghosts on
/// scroll) but not a real screen wipe: `Terminal::clear()` emits an ED2
/// Clear-All escape before the frame is redrawn, and terminals that paint
/// image placeholder cells non-atomically flash blank during the
/// clear-then-repaint on every scroll tick (issue #404). Overwriting every
/// cell in place inside the surrounding synchronized update repaints
/// atomically instead.
pub(crate) fn invalidate_previous_terminal_buffer<B: ratatui::backend::Backend>(
    terminal: &mut ratatui::Terminal<B>,
) {
    // `swap_buffers` resets the inactive buffer and flips. Two swaps with a
    // sentinel fill in between leave: previous = all-sentinel, current = reset
    // and ready for the next `draw`.
    terminal.swap_buffers();
    let sentinel = full_repaint_sentinel_cell();
    for cell in terminal.current_buffer_mut().content.iter_mut() {
        *cell = sentinel.clone();
    }
    terminal.swap_buffers();
}
