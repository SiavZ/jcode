// Purpose: Track pending text, image payloads and cancellation acknowledgements across delivery races.
// Invariants: Correlate requests by identity and wait for cancellation confirmation before replaying stranded input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/recovery_state.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/clear_ack.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
use super::*;

/// How long queue dispatch waits for the server's by-id cancel answer before
/// falling back to a clear-all request, whose Ack must precede replay.
const SOFT_INTERRUPT_RECOVERY_TIMEOUT: Duration = Duration::from_secs(5);

mod recovery_state;
pub(in crate::tui::app) use recovery_state::SoftInterruptRecovery;

impl App {
    pub(in crate::tui::app) fn track_pending_soft_interrupt(
        &mut self,
        request_id: u64,
        content: String,
    ) {
        self.track_pending_soft_interrupt_with_images(request_id, content, Vec::new());
    }

    pub(in crate::tui::app) fn track_pending_soft_interrupt_with_images(
        &mut self,
        request_id: u64,
        content: String,
        images: Vec<(String, String)>,
    ) {
        let content_bytes = content.len();
        let content_chars = content.chars().count();
        if self.pending_soft_interrupts.is_empty() {
            self.sent_soft_interrupts.clear();
            self.pending_soft_interrupt_images.clear();
            if let Some(SoftInterruptRecovery::ClearAll(_, _, covered)) =
                &mut self.soft_interrupt_recovery
            {
                *covered = 0;
            }
        }
        if !images.is_empty() {
            // Keyed by request: distinct videos can have identical marker text.
            self.pending_soft_interrupt_images
                .push((request_id, images));
        }
        self.sent_soft_interrupts
            .push((request_id, content.clone()));
        self.pending_soft_interrupt_requests
            .push((request_id, content.clone()));
        self.pending_soft_interrupts.push(content);
        crate::logging::info(&format!(
            "REMOTE_SOFT_INTERRUPT_TRACK_PENDING id={} content_bytes={} content_chars={} pending_requests={} pending_messages={}",
            request_id,
            content_bytes,
            content_chars,
            self.pending_soft_interrupt_requests.len(),
            self.pending_soft_interrupts.len()
        ));
    }

    pub(super) fn acknowledge_pending_soft_interrupt(&mut self, request_id: u64) -> bool {
        if let Some(SoftInterruptRecovery::ClearAll(id, _, covered)) = self.soft_interrupt_recovery
            && id == request_id
        {
            let mut recovered = Vec::new();
            let mut images = Vec::new();
            for _ in 0..covered.min(self.pending_soft_interrupts.len()) {
                let (content, payload) = self.remove_pending_soft_interrupt(0);
                images.extend(payload);
                recovered.push(content);
            }
            self.soft_interrupt_recovery = None;
            recovered.append(&mut self.queued_messages);
            images.append(&mut self.queued_message_images);
            self.queued_messages = recovered;
            self.queued_message_images = images;
            self.set_status_notice("Recovered queued interleave after turn finished");
            return true;
        }
        if let Some(index) = self
            .pending_soft_interrupt_requests
            .iter()
            .position(|(id, _)| *id == request_id)
        {
            self.pending_soft_interrupt_requests.remove(index);
            crate::logging::info(&format!(
                "REMOTE_SOFT_INTERRUPT_ACK_MATCHED id={} pending_requests={} pending_messages={}",
                request_id,
                self.pending_soft_interrupt_requests.len(),
                self.pending_soft_interrupts.len()
            ));
            true
        } else {
            if !self.pending_soft_interrupt_requests.is_empty() {
                crate::logging::info(&format!(
                    "REMOTE_SOFT_INTERRUPT_ACK_UNMATCHED id={} pending_requests={} pending_messages={}",
                    request_id,
                    self.pending_soft_interrupt_requests.len(),
                    self.pending_soft_interrupts.len()
                ));
            }
            false
        }
    }

    pub(super) fn clear_pending_soft_interrupt_tracking(&mut self) {
        crate::logging::info(&format!(
            "REMOTE_SOFT_INTERRUPT_TRACKING_CLEAR pending_requests={} pending_messages={}",
            self.pending_soft_interrupt_requests.len(),
            self.pending_soft_interrupts.len()
        ));
        self.pending_soft_interrupts.clear();
        self.pending_soft_interrupt_images.clear();
        self.pending_soft_interrupt_requests.clear();
        self.sent_soft_interrupts.clear();
        self.soft_interrupt_recovery = None;
    }

    /// Removes one pending soft interrupt with the attachments sent under its
    /// request ID.
    pub(in crate::tui::app) fn remove_pending_soft_interrupt(
        &mut self,
        index: usize,
    ) -> (String, Vec<(String, String)>) {
        // Reloaded messages have no IDs and precede the tracked suffix. They
        // never borrow attachments from a later request with the same prompt.
        let unnamed = self
            .pending_soft_interrupts
            .len()
            .saturating_sub(self.sent_soft_interrupts.len());
        let mut images = Vec::new();
        if index >= unnamed {
            let (request_id, _) = self.sent_soft_interrupts.remove(index - unnamed);
            self.pending_soft_interrupt_requests
                .retain(|(id, _)| *id != request_id);
            images = self.take_pending_soft_interrupt_images(request_id);
        }
        if self.sent_soft_interrupts.is_empty()
            && index < unnamed
            && let Some(request) = self
                .pending_soft_interrupt_requests
                .iter()
                .position(|(_, text)| text == &self.pending_soft_interrupts[index])
        {
            self.pending_soft_interrupt_requests.remove(request);
        }
        if let Some(SoftInterruptRecovery::ClearAll(_, _, covered)) =
            &mut self.soft_interrupt_recovery
            && index < *covered
        {
            *covered -= 1;
        }
        (self.pending_soft_interrupts.remove(index), images)
    }

    /// Server caller ids for every pending soft interrupt, or `None` when any
    /// of them cannot be named (restored from a reload snapshot, for example).
    fn pending_soft_interrupt_client_ids(&self) -> Option<Vec<String>> {
        let mut used = vec![false; self.sent_soft_interrupts.len()];
        let mut ids = Vec::with_capacity(self.pending_soft_interrupts.len());
        for pending in &self.pending_soft_interrupts {
            let index = self
                .sent_soft_interrupts
                .iter()
                .enumerate()
                .position(|(index, (_, sent))| !used[index] && sent == pending)?;
            used[index] = true;
            ids.push(crate::tui::backend::soft_interrupt_client_id(
                self.sent_soft_interrupts[index].0,
            ));
        }
        Some(ids)
    }

    /// True while the server has been asked which pending soft interrupts are
    /// still queued. Queue dispatch waits for the answer: requeueing first
    /// would resend a prompt the server already started as its own turn.
    pub(super) fn soft_interrupt_recovery_in_flight(&self) -> bool {
        self.soft_interrupt_recovery
            .is_some_and(|recovery| recovery.started().elapsed() < SOFT_INTERRUPT_RECOVERY_TIMEOUT)
    }

    pub(super) fn fail_soft_interrupt_recovery(&mut self, id: u64, message: &str) -> bool {
        if self
            .soft_interrupt_recovery
            .and_then(SoftInterruptRecovery::request_id)
            != Some(id)
        {
            return false;
        }
        // Invalidate the failed id so a late Ack cannot authorize replay.
        self.soft_interrupt_recovery = Some(SoftInterruptRecovery::RetryClear(Instant::now()));
        self.push_display_message(DisplayMessage::error(format!(
            "Queued interleave retained; server cancellation failed: {message}"
        )));
        self.set_status_notice("Queued interleave recovery failed");
        true
    }

    /// Apply the server's verdict on a by-id recovery cancel. Only interrupts
    /// the server still had queued (or never acknowledged) are requeued. One it
    /// already accepted is running or injected, so requeueing would duplicate it.
    pub(super) fn finish_soft_interrupt_recovery(
        &mut self,
        id: u64,
        cancelled: &[String],
        not_queued: &[String],
    ) -> bool {
        if !matches!(self.soft_interrupt_recovery, Some(SoftInterruptRecovery::ById(request, _)) if request == id)
        {
            return false;
        }
        self.soft_interrupt_recovery = None;
        let mut recovered = Vec::new();
        let mut images = Vec::new();
        let mut accepted = 0usize;
        // Server verdicts are grouped by outcome, not submission order. Both
        // groups can contain recoverable prompts when an unacknowledged send
        // never reached the server. Preserve send order so corrections cannot
        // overtake the prompts they correct.
        let verdicts: Vec<_> = self
            .sent_soft_interrupts
            .iter()
            .filter_map(|(request, _)| {
                let client_id = crate::tui::backend::soft_interrupt_client_id(*request);
                if cancelled.contains(&client_id) {
                    Some((client_id, true))
                } else if not_queued.contains(&client_id) {
                    Some((client_id, false))
                } else {
                    None
                }
            })
            .collect();
        for (client_id, was_queued) in verdicts {
            let Some(index) = self.sent_soft_interrupts.iter().position(|(request, _)| {
                crate::tui::backend::soft_interrupt_client_id(*request) == client_id
            }) else {
                continue;
            };
            let (request_id, content) = self.sent_soft_interrupts.remove(index);
            let unacked = self
                .pending_soft_interrupt_requests
                .iter()
                .position(|(request, _)| *request == request_id)
                .map(|index| self.pending_soft_interrupt_requests.remove(index))
                .is_some();
            let Some(pending) = self
                .pending_soft_interrupts
                .iter()
                .position(|pending| pending == &content)
            else {
                continue;
            };
            self.pending_soft_interrupts.remove(pending);
            let payload = self.take_pending_soft_interrupt_images(request_id);
            if was_queued || unacked {
                images.extend(payload);
                recovered.push(content);
            } else {
                accepted += 1;
            }
        }
        crate::logging::info(&format!(
            "RECOVERY_SOFT_INTERRUPT_RESULT request_id={} requeued={} already_accepted={} session_id={:?} queued={} pending_messages={}",
            id,
            recovered.len(),
            accepted,
            self.remote_session_id,
            self.queued_messages.len(),
            self.pending_soft_interrupts.len()
        ));
        if !recovered.is_empty() {
            recovered.append(&mut self.queued_messages);
            images.append(&mut self.queued_message_images);
            self.queued_messages = recovered;
            self.queued_message_images = images;
            self.set_status_notice("Recovered queued interleave after turn finished");
        }
        true
    }

    fn take_pending_soft_interrupt_images(&mut self, request_id: u64) -> Vec<(String, String)> {
        if let Some(index) = self
            .pending_soft_interrupt_images
            .iter()
            .position(|(pending, _)| *pending == request_id)
        {
            self.pending_soft_interrupt_images.remove(index).1
        } else {
            Vec::new()
        }
    }

    pub(super) fn mark_soft_interrupt_injected(&mut self, content: &str) -> Vec<(String, String)> {
        crate::logging::info(&format!(
            "REMOTE_SOFT_INTERRUPT_MARK_INJECTED content_bytes={} content_chars={} pending_requests={} pending_messages={}",
            content.len(),
            content.chars().count(),
            self.pending_soft_interrupt_requests.len(),
            self.pending_soft_interrupts.len()
        ));
        if let Some(images) = self.mark_combined_soft_interrupt_injected(content) {
            return images;
        }

        let mut injected_images = Vec::new();
        if let Some(index) = self
            .pending_soft_interrupts
            .iter()
            .position(|pending| pending == content)
        {
            // Its request went with it, by ID. Matching text here would drop
            // the ack tracking of a later identical prompt.
            injected_images = self.remove_pending_soft_interrupt(index).1;
        }

        injected_images
    }

    fn mark_combined_soft_interrupt_injected(
        &mut self,
        content: &str,
    ) -> Option<Vec<(String, String)>> {
        let mut combined = String::new();
        for (index, pending) in self.pending_soft_interrupts.iter().enumerate() {
            if index > 0 {
                combined.push_str("\n\n");
            }
            combined.push_str(pending);

            if combined == content {
                let count = index + 1;
                let mut images = Vec::new();
                for _ in 0..count {
                    images.extend(self.remove_pending_soft_interrupt(0).1);
                }
                return Some(images);
            }

            if !content.starts_with(&combined) {
                break;
            }
        }

        None
    }
}

mod continuation;
pub(super) use continuation::{
    recover_local_interleave_to_queue, recover_rejected_queued_continuation,
    recover_undelivered_queued_continuation,
};
pub(super) async fn recover_stranded_soft_interrupts(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    if app.pending_soft_interrupts.is_empty() {
        app.soft_interrupt_recovery = None;
        return false;
    }
    if app.is_processing || app.soft_interrupt_recovery_in_flight() {
        return false;
    }
    // The turn ended on this client, but the server may already have accepted
    // a pending interrupt: one that reaches an idle session starts its own
    // turn. Ask which are still queued and requeue only those. Blind requeueing
    // sent the same prompt twice and drew "Already processing a message".
    let previous_recovery = app.soft_interrupt_recovery.take();
    if let Some(recovery) = previous_recovery {
        crate::logging::info(&format!(
            "RECOVERY_SOFT_INTERRUPT_TIMEOUT session_id={:?} request_id={:?} elapsed_ms={} pending_messages={} queued={}",
            app.remote_session_id,
            recovery.request_id(),
            recovery.started().elapsed().as_millis(),
            app.pending_soft_interrupts.len(),
            app.queued_messages.len()
        ));
    }
    let client_ids = if previous_recovery.is_none() {
        app.pending_soft_interrupt_client_ids()
    } else {
        None
    };
    let requested = match client_ids {
        Some(ids) => remote
            .cancel_soft_interrupts_by_id(ids)
            .await
            .map(|id| SoftInterruptRecovery::ById(id, Instant::now())),
        None => remote.cancel_soft_interrupts().await.map(|id| {
            // Only this pending prefix was covered by the clear write.
            SoftInterruptRecovery::ClearAll(id, Instant::now(), app.pending_soft_interrupts.len())
        }),
    };
    match requested {
        Ok(recovery) => {
            crate::logging::info(&format!(
                "RECOVERY_SOFT_INTERRUPT_REQUESTED session_id={:?} request_id={:?} pending_messages={} queued={}",
                app.remote_session_id,
                recovery.request_id(),
                app.pending_soft_interrupts.len(),
                app.queued_messages.len()
            ));
            app.soft_interrupt_recovery = Some(recovery);
        }
        Err(err) => {
            app.soft_interrupt_recovery = Some(SoftInterruptRecovery::RetryClear(Instant::now()));
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to recover queued interleave message: {err}"
            )));
            app.set_status_notice("Queued interleave recovery failed");
        }
    }
    false
}
