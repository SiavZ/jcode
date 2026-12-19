// Purpose: Retry stuck history loads, rearm starved follow-ups and cancel stalled active turns.
// Invariants: Bound history retries, defer to arriving frames and allow upstream idle handling to fire first.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote_stall_guard_tests.rs
// └── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
use super::*;

/// First wait before the watchdog re-requests history. Generous enough that a
/// normal (slow) bootstrap completes on its own, short enough that a genuinely
/// stuck session recovers in seconds instead of requiring a manual `/restart`.
const REMOTE_HISTORY_RECOVERY_FIRST_DELAY: Duration = Duration::from_secs(6);
const REMOTE_HISTORY_DELTA_RECOVERY_DELAY: Duration = Duration::from_secs(30);
/// Spacing between subsequent re-requests after the first one.
const REMOTE_HISTORY_RECOVERY_RETRY_INTERVAL: Duration = Duration::from_secs(5);
/// How many times we re-request history before giving up and telling the user
/// to `/restart`. Bounded so a server that genuinely never answers does not
/// spin forever.
pub(super) const REMOTE_HISTORY_RECOVERY_MAX_ATTEMPTS: u32 = 4;

/// Watchdog for the "stuck on loading session…" bug.
///
/// Every remote prompt path is gated behind `RemoteConnection::has_loaded_history()`:
/// `submit_prepared_remote_input` parks prompts in `pending_prompt_before_history`,
/// and `process_remote_followups` returns early at the `!has_loaded_history()`
/// gate. That gate only clears when the server delivers a `History` event. If
/// that event never arrives after a (re)connect or reload handoff (dropped
/// event, momentarily busy agent, or a path that returned without history), the
/// client is stuck forever showing "loading session…" and the only escape is a
/// manual `/restart`.
///
/// This watchdog detects a connection that has been waiting too long for the
/// bootstrap history and re-requests it a bounded number of times. If history
/// still never loads, it surfaces an actionable message instead of leaving the
/// user staring at a frozen header.
pub(super) async fn recover_stuck_remote_history(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    // Once history has loaded the watchdog has nothing to do; make sure its
    // budget is cleared so a later rewind-triggered reload starts fresh.
    if remote.has_loaded_history() {
        if app.remote_history_wait_started.is_some() {
            app.clear_remote_history_wait();
        }
        return false;
    }

    // A pending server reload intentionally leaves history unloaded until the
    // reload fires (see `process_remote_followups`); don't fight that path.
    if app.pending_server_reload {
        return false;
    }

    // Only meaningful for an established remote client connection. During the
    // initial connect/reconnect handshake the run loop drives history loading
    // directly, and there is no point re-requesting before we've attached.
    if !app.is_remote {
        return false;
    }

    let now = Instant::now();
    let waited = match app.remote_history_wait_started {
        Some(started) => now.saturating_duration_since(started),
        None => {
            // Begin tracking from the first tick that observes unloaded history
            // on a live connection.
            app.remote_history_wait_started = Some(now);
            return false;
        }
    };

    if waited < REMOTE_HISTORY_RECOVERY_FIRST_DELAY {
        return false;
    }

    // A Subscribe carrying a history base is still queued server-side (during
    // a reconnect storm setup alone can take >10s). Requests are processed in
    // order, so a GetHistory now would only arrive after that History anyway,
    // and it would make the server send the full multi-MB transcript instead
    // of the delta. Give the pending bootstrap much longer before re-requesting.
    if app.advertised_history_base.is_some() && waited < REMOTE_HISTORY_DELTA_RECOVERY_DELAY {
        return false;
    }

    // A large newline-delimited History event may take longer than the
    // watchdog delay to arrive. Once any part of a frame is buffered, the
    // response was not dropped: it is actively being assembled by the reader.
    // Re-requesting here queues another complete (potentially tens-of-MB)
    // History payload behind the first and can keep the connection saturated
    // for minutes. Let the in-flight frame finish instead.
    if remote.has_buffered_inbound_frame() {
        return false;
    }

    if app.remote_history_recovery_attempts >= REMOTE_HISTORY_RECOVERY_MAX_ATTEMPTS {
        // We've exhausted re-requests. Surface a one-time actionable hint so the
        // user isn't stuck on a silent "loading session…" forever.
        if app.remote_history_recovery_last_attempt.is_some() {
            crate::logging::warn(
                "Remote history never loaded after repeated re-requests; session is stuck on \
                 'loading session…'. Advising /restart.",
            );
            app.push_display_message(DisplayMessage::system(
                "⚠ Still loading session… the server hasn't sent the conversation history. \
                 This usually clears on its own; if it persists, run /restart to reconnect."
                    .to_string(),
            ));
            app.set_status_notice("Session history not loading - try /restart");
            // Clear last_attempt so we don't repeat the message every tick, but
            // keep attempts at max so we don't re-enter the retry path.
            app.remote_history_recovery_last_attempt = None;
            return true;
        }
        return false;
    }

    // Rate-limit re-requests so we don't flood the server.
    if let Some(last) = app.remote_history_recovery_last_attempt
        && now.saturating_duration_since(last) < REMOTE_HISTORY_RECOVERY_RETRY_INTERVAL
    {
        return false;
    }

    app.remote_history_recovery_attempts += 1;
    app.remote_history_recovery_last_attempt = Some(now);
    crate::logging::warn(&format!(
        "Remote history still not loaded after {}s; re-requesting session history (attempt {}/{}, session={:?})",
        waited.as_secs(),
        app.remote_history_recovery_attempts,
        REMOTE_HISTORY_RECOVERY_MAX_ATTEMPTS,
        app.remote_session_id,
    ));
    match remote.request_history().await {
        Ok(_) => {
            app.set_status_notice("Loading session… re-requesting history");
        }
        Err(err) => {
            crate::logging::error(&format!(
                "History recovery re-request failed: {err}; will retry on next watchdog tick"
            ));
        }
    }
    true
}

/// How long a queued follow-up may sit undispatched on an idle client before
/// the starvation watchdog treats it as stranded.
pub(super) const QUEUED_FOLLOWUP_STARVATION_TIMEOUT: Duration = Duration::from_secs(30);

/// Recover the "👉 Auto-poking: N incomplete todos" + spinner-forever state
/// where no request is actually in flight.
///
/// `schedule_auto_poke_followup_if_needed` pushes the continuation onto
/// `queued_messages` and sets `pending_queued_dispatch`. The event loop clears
/// that flag and calls `process_remote_followups`, which returns early WITHOUT
/// sending whenever one of its gates is closed (history not loaded, an earlier
/// pending prompt/split/transfer branch returning first, or `is_processing`
/// still true from a turn whose terminal event was dropped). The flag is
/// already consumed by then, and nothing re-arms it: the follow-up sits in
/// `queued_messages`, `App::is_processing()` keeps reporting true because the
/// queue is non-empty, and the spinner spins while the model is idle.
///
/// `detect_and_cancel_stall` does not cover this: it only runs while
/// `app.is_processing`, which is false in this variant. So track how long a
/// queued follow-up has been idle-but-undispatched and re-arm the dispatch past
/// the timeout, logging it so a recurrence is diagnosable from logs alone.
pub(super) fn detect_starved_queued_followup(app: &mut App) -> bool {
    let starved_candidate =
        !app.is_processing && !app.pending_queued_dispatch && app.has_queued_followups();
    if !starved_candidate {
        app.queued_followup_starved_since = None;
        return false;
    }
    let since = *app
        .queued_followup_starved_since
        .get_or_insert_with(Instant::now);
    let idle_for = since.elapsed();
    if idle_for < QUEUED_FOLLOWUP_STARVATION_TIMEOUT {
        return false;
    }
    crate::logging::warn(&format!(
        "QUEUED_FOLLOWUP_STARVED queued_messages={} hidden_reminders={} interleave={} idle_for_secs={} re-arming dispatch",
        app.queued_messages.len(),
        app.hidden_queued_system_messages.len(),
        app.interleave_message.is_some(),
        idle_for.as_secs(),
    ));
    app.queued_followup_starved_since = None;
    app.pending_queued_dispatch = true;
    true
}

/// Client-side stall budget before the TUI cancels an in-flight turn.
///
/// The server relays provider events over the local socket; when the upstream
/// model reasons silently, no events cross the socket, so a hardcoded short
/// watchdog cannot distinguish a dead connection from a healthy long think
/// (issue #434). Derive it from `[provider] stream_idle_timeout_secs`, scaled by
/// the largest reasoning-effort multiplier because effort is invisible here,
/// plus grace so the server-side idle timeout (which produces a visible error
/// event) always fires first. Never below 2 minutes.
pub(super) fn stall_timeout() -> Duration {
    const MIN_STALL_TIMEOUT: Duration = Duration::from_secs(2 * 60);
    const GRACE: Duration = Duration::from_secs(30);
    let provider_idle = crate::provider::max_stream_idle_timeout();
    provider_idle.saturating_add(GRACE).max(MIN_STALL_TIMEOUT)
}

/// Human-readable stall duration for user-facing stall messages, e.g.
/// "2 minutes", "3.5 minutes", or "90 seconds".
pub(super) fn format_stall_duration(timeout: Duration) -> String {
    let secs = timeout.as_secs();
    if secs < 120 {
        format!("{} seconds", secs)
    } else if secs.is_multiple_of(60) {
        format!("{} minutes", secs / 60)
    } else {
        format!("{:.1} minutes", secs as f64 / 60.0)
    }
}

pub(in crate::tui::app) async fn detect_and_cancel_stall(
    app: &mut App,
    remote: &mut RemoteConnection,
) {
    let stall_timeout = stall_timeout();
    let exempt_from_stall_guard = matches!(
        app.status,
        ProcessingStatus::RunningTool(_) | ProcessingStatus::WaitingForNetwork { .. }
    );
    if app.is_processing && !exempt_from_stall_guard {
        let stalled = app
            .last_stream_activity
            .map(|t| t.elapsed() > stall_timeout)
            .unwrap_or_else(|| {
                app.processing_started
                    .map(|t| t.elapsed() > stall_timeout)
                    .unwrap_or(false)
            });
        if stalled {
            if let Some(snapshot) = app.remote_resume_activity.clone() {
                let elapsed = app
                    .last_stream_activity
                    .map(|t| t.elapsed())
                    .or(app.processing_started.map(|t| t.elapsed()));
                crate::logging::warn(&format!(
                    "Protocol stall guard: resumed session {} is still marked processing by history snapshot (tool={:?}, snapshot_age={:?}) but no corroborating live events arrived after {:?}; deferring client-side cancel",
                    snapshot.session_id,
                    snapshot.current_tool_name,
                    snapshot.observed_at.elapsed(),
                    elapsed
                ));
                app.last_stream_activity = Some(Instant::now());
                app.status = match snapshot.current_tool_name {
                    Some(tool_name) => ProcessingStatus::RunningTool(tool_name),
                    None => ProcessingStatus::Thinking(Instant::now()),
                };
                return;
            }
            crate::logging::warn(&format!(
                "Stream stall detected: no server events for {:?}, cancelling",
                app.last_stream_activity
                    .map(|t| t.elapsed())
                    .or(app.processing_started.map(|t| t.elapsed()))
            ));
            let _ = remote.cancel_with_reason("stall_guard").await;
            app.is_processing = false;
            app.clear_visible_turn_started();
            app.status = ProcessingStatus::Idle;
            app.hold_current_remote_request();
            app.processing_started = None;
            app.last_stream_activity = None;
            if !app.streaming.streaming_text.is_empty() {
                let content = app.take_streaming_text();
                let content = app.collapse_reasoning_for_commit(content);
                if !content.trim().is_empty() {
                    app.push_display_message(DisplayMessage {
                        role: "assistant".to_string(),
                        content,
                        tool_calls: vec![],
                        duration_secs: None,
                        title: None,
                        tool_data: None,
                    });
                }
            }
            let stall_desc = format_stall_duration(stall_timeout);
            if !app.schedule_pending_remote_retry(&format!(
                "⚠ Stream stalled (no response for {stall_desc}). Processing cancelled.",
            )) {
                // Keep a dispatched-but-unfinished queued follow-up on the
                // queue instead of silently dropping it (issue #391).
                let recovered = recover_undelivered_queued_continuation(app, "stream stall");
                app.clear_pending_remote_retry();
                if recovered {
                    app.push_display_message(DisplayMessage::system(format!(
                        "⚠ Stream stalled (no response for {stall_desc}). Processing cancelled. Your queued follow-up stays queued.",
                    )));
                } else {
                    app.push_display_message(DisplayMessage::system(format!(
                        "⚠ Stream stalled (no response for {stall_desc}). Processing cancelled. You can resend your message. Raise `[provider] stream_idle_timeout_secs` in config.toml if your model thinks silently for longer.",
                    )));
                }
            }
        }
    }
}
