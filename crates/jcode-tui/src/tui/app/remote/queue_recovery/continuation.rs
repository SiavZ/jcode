// Purpose: Restore rejected or disconnected queued submissions and local interleaves.
// Invariants: Prepend recovered data in delivery order and avoid replaying uncertain user sends after disconnect.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-base/src/logging.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// └── crates/jcode-tui/src/tui/app/remote/watchdog.rs
use super::*;

/// Recover an in-flight queued continuation back into the queue.
///
/// A queued follow-up that was already taken from `queued_messages` and handed
/// to `begin_remote_send` lives only in `rate_limit_pending_message` while it
/// is in flight. That pending shape (`is_system` with `auto_retry == false`)
/// has no retry path: the tick resend requires a rate-limit reset timestamp
/// and the disconnect resend requires `auto_retry`. If the connection dies
/// before the turn completes (typically a server reload handoff racing the
/// dispatch), clearing the pending message silently drops the user's queued
/// message (issue #391). Instead, put it back at the front of the queue so it
/// is re-sent once the turn is proven idle after reconnect, which is the
/// queue's contract.
pub(in crate::tui::app::remote) fn recover_undelivered_queued_continuation(
    app: &mut App,
    reason: &str,
) -> bool {
    recover_queued_continuation(app, reason, false)
}

/// A busy rejection proves the send was not accepted, including user follow-ups
/// and automatic reminders. Disconnect recovery remains narrower because an
/// uncertain delivery could otherwise replay work the server already accepted.
pub(in crate::tui::app::remote) fn recover_rejected_queued_continuation(app: &mut App) -> bool {
    recover_queued_continuation(app, "server busy rejection", true)
}

fn recover_queued_continuation(app: &mut App, reason: &str, rejected: bool) -> bool {
    let is_recoverable = app
        .rate_limit_pending_message
        .as_ref()
        .is_some_and(|pending| {
            (rejected || pending.is_system && !pending.auto_retry)
                && (!pending.content.trim().is_empty()
                    || !pending.images.is_empty()
                    || pending.system_reminder.is_some())
        });
    if !is_recoverable {
        return false;
    }
    let Some(pending) = app.rate_limit_pending_message.take() else {
        return false;
    };
    app.rate_limit_reset = None;
    crate::logging::info(&format!(
        "RECOVERY_CONTINUATION_REQUEUED reason={:?} content_chars={} has_reminder={} session_id={:?} request_id={:?} queued_before={} images={}",
        reason,
        pending.content.chars().count(),
        pending.system_reminder.is_some(),
        app.remote_session_id,
        app.current_message_id,
        app.queued_messages.len(),
        pending.images.len()
    ));
    if let Some(reminder) = pending.system_reminder {
        app.hidden_queued_system_messages.insert(0, reminder);
    }
    if !pending.content.trim().is_empty() || !pending.images.is_empty() {
        app.queued_messages.insert(0, pending.content);
        app.queued_message_images.splice(0..0, pending.images);
    }
    true
}

pub(in crate::tui::app::remote) fn recover_local_interleave_to_queue(
    app: &mut App,
    reason: &str,
) -> bool {
    let Some(interleave) = app.interleave_message.take() else {
        return false;
    };
    if interleave.trim().is_empty() && app.interleave_images.is_empty() {
        app.interleave_images.clear();
        return false;
    }

    crate::logging::info(&format!(
        "RECOVERY_INTERLEAVE_REQUEUED reason={:?} session_id={:?} request_id={:?} content_bytes={} queued_before={}",
        reason,
        app.remote_session_id,
        app.current_message_id,
        interleave.len(),
        app.queued_messages.len()
    ));
    app.queued_messages.insert(0, interleave);
    app.queued_message_images
        .splice(0..0, std::mem::take(&mut app.interleave_images));
    true
}
