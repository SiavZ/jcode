// Purpose: Decide when a pending cloud handoff may dispatch, track cloud recovery reminders and interrupt a turn once the cloud host is ready.
// Invariants: A handoff is canceled when the active session changed or unsent work would be lost, and a ready move interrupts the turn at most once per request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: std [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) fn has_pending_cloud_recovery(&self) -> bool {
        self.cloud_recovery_auto_pending && self.cloud_recovery_reminder().is_some()
    }

    pub(in crate::tui::app) fn cloud_recovery_reminder(&self) -> Option<String> {
        self.cloud_recovery_context
            .as_ref()
            .filter(|(session, _)| session == &super::super::commands::active_session_id(self))
            .map(|(_, context)| context.clone())
    }

    pub(in crate::tui::app) fn take_cloud_recovery_reminder(&mut self) -> Option<String> {
        let reminder = self.cloud_recovery_reminder();
        if reminder.is_some() {
            self.cloud_recovery_context = None;
            self.cloud_recovery_auto_pending = false;
        }
        reminder
    }

    /// Drain the running job or dispatch a pending handoff when idle.
    pub(in crate::tui::app) fn cloud_handoff_blocks_work(&self) -> bool {
        (self.pending_cloud_handoff.is_some() && !self.cloud_handoff_draining_reminders())
            || self
                .cloud_job
                .as_ref()
                .is_some_and(|job| !matches!(job.command, CloudCommand::Prepare { .. }))
            || self.cloud_handoff_requested.is_some()
    }

    /// Queued system reminders (background task results, monitors) are
    /// delivered to the agent before a pending handoff moves the session, so
    /// they never block or get lost. Only reminder-only queues drain here.
    pub(in crate::tui::app) fn cloud_handoff_draining_reminders(&self) -> bool {
        self.pending_cloud_handoff.is_some()
            && self.cloud_job.is_none()
            && self.cloud_handoff_requested.is_none()
            && !self.hidden_queued_system_messages.is_empty()
            && self.queued_messages.is_empty()
            && self.queued_commands.is_empty()
    }

    pub(in crate::tui::app) fn has_unsent_handoff_work(
        &self,
        accepted_command: Option<&str>,
    ) -> bool {
        !self.unsent_handoff_work(accepted_command).is_empty()
    }

    // Report categories, never private draft contents, so an empty-looking
    // composer does not leave users guessing which queue blocked the move.
    pub(super) fn unsent_handoff_work(&self, accepted_command: Option<&str>) -> Vec<&'static str> {
        let draft = self.input.trim();
        [
            (
                !draft.is_empty() && accepted_command != Some(draft),
                "composer draft",
            ),
            (!self.queued_messages.is_empty(), "queued messages"),
            (!self.queued_commands.is_empty(), "queued commands"),
            (!self.pending_images.is_empty(), "image attachments"),
            (!self.pasted_contents.is_empty(), "pasted contents"),
            (
                self.interleave_message
                    .as_ref()
                    .is_some_and(|text| !text.is_empty()),
                "pending interleave message",
            ),
            (
                !self.interleave_images.is_empty(),
                "pending interleave images",
            ),
            (
                !self.pending_soft_interrupts.is_empty(),
                "pending interrupts",
            ),
            (
                !self.pending_soft_interrupt_requests.is_empty(),
                "unacknowledged interrupts",
            ),
        ]
        .into_iter()
        .filter_map(|(present, label)| present.then_some(label))
        .collect()
    }

    /// Shared by polling and deterministic dispatch tests. No process starts here.
    pub(super) fn take_ready_cloud_handoff(&mut self) -> Option<PendingCloudHandoff> {
        if !self.cloud_handoff_can_dispatch() {
            return None;
        }
        let pending = self.pending_cloud_handoff.as_ref()?;
        if matches!(
            pending.command,
            CloudCommand::Move { .. } | CloudCommand::MoveSelected { .. }
        ) && !pending.prepared
        {
            return None;
        }
        let changed_session = pending.session_id != super::super::commands::active_session_id(self);
        let would_lose_work = !matches!(pending.command, CloudCommand::Replace { .. })
            && self.has_unsent_handoff_work(None);
        if changed_session || would_lose_work {
            self.pending_cloud_handoff = None;
            let reason = if changed_session {
                "the active session changed. Retry /cloud or /local from the session you want to move".to_string()
            } else {
                format!(
                    "{} would be lost. Send or save that work, then retry /cloud or /local",
                    self.unsent_handoff_work(None).join(", ")
                )
            };
            self.push_display_message(DisplayMessage::error(format!(
                "Pending cloud handoff canceled: {reason}. Nothing was removed."
            )));
            return None;
        }
        self.pending_cloud_handoff.take()
    }

    /// A move waits for the host to be prepared while the turn keeps running.
    /// Once the host is ready, stop the turn so the transfer starts right away.
    /// The moved session gets a continue message, so the agent resumes the
    /// interrupted task on the cloud host. Interrupts at most once per request.
    pub(super) fn interrupt_turn_for_ready_handoff(&mut self) {
        let Some(pending) = self.pending_cloud_handoff.as_ref() else {
            return;
        };
        // Only cloud moves get a continue message on arrival. `/local` keeps
        // waiting for the turn so an interrupted task is not silently dropped.
        let ready = matches!(
            pending.command,
            CloudCommand::Move { .. } | CloudCommand::MoveSelected { dry_run: false, .. }
        ) && pending.prepared;
        if !ready
            || !self.is_processing
            || self.cloud_job.is_some()
            || self.cloud_interrupt_sent_for == Some(pending.request_id)
            || pending.session_id != super::super::commands::active_session_id(self)
            || self.has_unsent_handoff_work(None)
        {
            return;
        }
        self.cloud_interrupt_sent_for = Some(pending.request_id);
        self.cancel_requested = true;
        self.cloud_remote_interrupt_pending = true;
        self.set_status_notice("Interrupting turn to start cloud transfer...");
    }

    #[cfg(test)]
    pub(in crate::tui::app) fn poll_cloud_job_interrupt_only_for_test(&mut self) {
        self.interrupt_turn_for_ready_handoff();
    }

    /// Remote mode: the running turn lives in the daemon, so the interrupt
    /// must be sent over the socket. Returns true once per interrupt.
    pub(in crate::tui::app) fn take_cloud_remote_interrupt(&mut self) -> bool {
        let take = std::mem::take(&mut self.cloud_remote_interrupt_pending);
        if take {
            // The daemon owns the turn here, so the local flag must not linger
            // and cancel a later turn.
            self.cancel_requested = false;
        }
        take
    }

    pub(super) fn cloud_handoff_can_dispatch(&self) -> bool {
        !self.is_processing
            && self.hidden_queued_system_messages.is_empty()
            && !self.pending_turn
            && self.cloud_job.is_none()
            && self.cloud_handoff_requested.is_none()
            && !self.should_quit
    }
}
