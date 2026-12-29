// Purpose: Save the transcript that delivers queued messages, then drop their copies in the queue file.
// Invariants: A copy goes only after the transcript that names it is synced. A failed removal is tried again and a failed save is retried with growing pauses.
use super::Agent;
use crate::logging;
use crate::session::SaveOutcome;
use anyhow::Result;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_RETRY: Duration = Duration::from_secs(2);
const LONGEST_RETRY: Duration = Duration::from_secs(300);

/// What the delivery of queued messages still owes the disk.
#[derive(Default)]
pub(in crate::agent) struct DeliveryState {
    /// Delivered messages whose copy could not be dropped yet.
    undropped: std::sync::Mutex<Vec<String>>,
    /// Saves that failed since the last delivery, and when to try the next.
    failed_saves: u32,
    retry_at: Option<Instant>,
    /// A task already waits for `retry_at`.
    retry_scheduled: bool,
}

impl Agent {
    /// A duplicate acknowledgement belongs only to the same steer.
    pub(crate) fn check_steer_receipt(
        &self,
        id: &str,
        content: &str,
        images: &[(String, String)],
    ) -> Result<bool> {
        use crate::soft_interrupt_store::steer;
        let receipt = steer::receipt(id);
        if let Some(row) = self.session.messages.iter().find(|m| m.id == receipt) {
            anyhow::ensure!(
                super::delivery::same_payload(row, content, images),
                "This steer ID was used for a different message"
            );
            return Ok(true);
        }
        steer::check_attempt(self.session_id(), id, content, images)
    }

    pub(in crate::agent) fn prepare_claude_group(&mut self, start: usize) -> Result<()> {
        let prepared = self.ensure_execution_owner().and_then(|()| {
            if self.execution_lock.is_some() {
                self.session
                    .prepare_claude_input(start, &self.input_owner)?;
                self.claude_transient.clear();
            }
            Ok(())
        });
        if prepared.is_err() {
            self.note_failed_save();
        }
        prepared
    }

    /// Save the transcript, which now holds the messages `client_ids`, and drop
    /// their disk copies. False when the session moved to another machine and
    /// nothing was written.
    pub(in crate::agent) fn commit_deliveries(&mut self, client_ids: Vec<String>) -> Result<bool> {
        self.ensure_execution_owner()?;
        let saved = if self.on_claude_code() && self.execution_lock.is_some() {
            self.session.save_claude_delivery()
        } else if client_ids.is_empty() {
            self.session.save().map(|()| !self.session_lease_blocked())
        } else {
            let outcome = self.session.save_delivery();
            outcome.map(|outcome| matches!(outcome, SaveOutcome::Written { .. }))
        };
        match &saved {
            Ok(true) => {
                self.deliveries.failed_saves = 0;
                self.deliveries.retry_at = None;
                self.drop_delivered(client_ids);
            }
            Ok(false) => (),
            Err(_) => self.note_failed_save(),
        }
        saved
    }

    /// The same for one message a remote loop made of the queued `client_ids`.
    /// The remote model read it, so it stays in the transcript whatever happens.
    pub(super) fn commit_relayed(&mut self, client_ids: &[String]) {
        // Only one id fits the entry. Point the other copies at it first.
        if client_ids.len() > 1
            && let Some(entry) = self.session.messages.last()
            && let Err(error) =
                crate::soft_interrupt_store::join(self.session_id(), client_ids, &entry.id)
        {
            logging::warn(&format!("Joined messages are not marked: {error:#}"));
        }
        if let Err(error) = self.commit_deliveries(client_ids.to_vec()) {
            // The next save that works also holds this message.
            self.remember_undropped(client_ids.to_vec());
            logging::warn(&format!(
                "Failed to persist relayed soft interrupt for {}: {error:#}",
                self.session_id()
            ));
        }
    }

    /// The transcript on disk holds these messages.
    fn drop_delivered(&self, client_ids: Vec<String>) {
        let mut ids = self.take_undropped();
        ids.extend(client_ids);
        let held = || crate::soft_interrupt_store::holds_any(self.session_id(), &ids);
        // Most input has no copy, and then nothing to sync for.
        if ids.is_empty() || matches!(held(), Ok(false)) {
            return;
        }
        // Without the sync a power loss could take the message from both files.
        if let Err(error) = self.session.sync_saved() {
            logging::warn(&format!(
                "Delivered messages of {} keep their copy: {error:#}",
                self.session_id()
            ));
            return self.remember_undropped(ids);
        }
        self.forget_soft_interrupts(ids);
    }

    /// Drop the disk copies of messages that the synced transcript holds, or
    /// that have nothing to run. What fails is tried again at the next save.
    pub(crate) fn forget_soft_interrupts(&self, client_ids: Vec<String>) {
        if client_ids.is_empty() {
            return;
        }
        if let Err(error) =
            crate::soft_interrupt_store::remove_by_client_ids(self.session_id(), &client_ids)
        {
            logging::warn(&format!(
                "Failed to drop delivered messages of {}: {error:#}",
                self.session_id()
            ));
            self.remember_undropped(client_ids);
        }
    }

    fn remember_undropped(&self, ids: Vec<String>) {
        let undropped = self.deliveries.undropped.lock();
        undropped
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(ids);
    }

    pub(in crate::agent) fn take_undropped(&self) -> Vec<String> {
        let undropped = self.deliveries.undropped.lock();
        std::mem::take(&mut *undropped.unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// The ids of the queued messages that the transcript holds.
    pub(in crate::agent) fn delivered_ids(&self) -> Vec<String> {
        let ids = self.session.messages.iter().map(|message| &message.id);
        ids.filter(|id| crate::soft_interrupt_store::delivery_id(id).is_some())
            .cloned()
            .collect()
    }

    /// Take input that no file holds and no model read out of the transcript.
    pub(in crate::agent) fn take_back_input(&mut self, start: usize) {
        self.session.truncate_messages(start);
        // The compaction manager counted it.
        self.seed_compaction_from_session();
    }

    fn note_failed_save(&mut self) {
        let pause = FIRST_RETRY.saturating_mul(1 << self.deliveries.failed_saves.min(16));
        self.deliveries.failed_saves += 1;
        self.deliveries.retry_at = Some(Instant::now() + pause.min(LONGEST_RETRY));
    }

    /// How long a queued message must still wait for the disk before it may
    /// start a turn. Tries the disk once the last pause is over.
    pub(crate) fn disk_retry_delay(&mut self) -> Option<Duration> {
        let left = |at: Instant| at.saturating_duration_since(Instant::now());
        let delay = left(self.deliveries.retry_at?);
        if !delay.is_zero() {
            return Some(delay);
        }
        if let Err(error) = self.persist_session_now() {
            self.note_failed_save();
            logging::warn(&format!(
                "The disk still takes no save of {}: {error:#}",
                self.session_id()
            ));
            return self.deliveries.retry_at.map(left);
        }
        None
    }

    /// False when a task already waits for the disk.
    pub(crate) fn schedule_disk_retry(&mut self) -> bool {
        !std::mem::replace(&mut self.deliveries.retry_scheduled, true)
    }

    pub(crate) fn disk_retry_due(&mut self) {
        self.deliveries.retry_scheduled = false;
    }
}
