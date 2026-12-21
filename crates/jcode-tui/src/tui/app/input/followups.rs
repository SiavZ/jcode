// Purpose: Prioritize user follow-ups, interrupt acknowledgments, loops and automatic continuations.
// Invariants: Bound interrupt waits and stop automatic continuation after repeated guardrail refusals.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// └── crates/jcode-tui/src/tui/connection.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/ssh_loop_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// └── crates/jcode-tui/src/tui/app/turn/execute.rs
use super::*;

impl App {
    /// True when the user typed a follow-up prompt while this turn ran, and
    /// it has not reached the model yet. Esc then means "stop this and run my
    /// new prompt" rather than "stop everything", so the follow-up is kept
    /// and auto-continuation stays on. Automatic pokes do not count.
    pub(in crate::tui::app) fn has_pending_user_followup(&self) -> bool {
        self.interleave_message
            .as_deref()
            .is_some_and(|message| !message.trim().is_empty())
            || self
                .pending_soft_interrupts
                .iter()
                .any(|message| !message.trim().is_empty())
            || self.queued_messages.iter().any(|message| {
                !message.trim().is_empty() && !super::super::commands::is_poke_message(message)
            })
    }

    /// While an Esc redirect waits for the server's Interrupted event, hold
    /// queued dispatch. On timeout (Interrupted never came), release the hold
    /// and arm dispatch so the follow-up is never stranded.
    pub(in crate::tui::app) fn awaiting_remote_interrupt_ack(&mut self) -> bool {
        match self.remote_interrupt_ack_deadline {
            Some(deadline) if Instant::now() < deadline => true,
            Some(_) => {
                self.remote_interrupt_ack_deadline = None;
                crate::logging::warn(
                    "ESC_REDIRECT_INTERRUPT_ACK_TIMEOUT releasing held follow-up dispatch",
                );
                if self.has_pending_user_followup() {
                    self.pending_queued_dispatch = true;
                }
                false
            }
            None => false,
        }
    }

    /// True when a startup submission is staged and ready to auto-send.
    ///
    /// Headed spawns (and reloads with a resume prompt) stage their initial
    /// prompt into `self.input` and set `submit_input_on_startup`, rather than
    /// pushing onto `queued_messages`. The post-connect dispatcher must treat
    /// this as pending work so the prompt is actually submitted once the remote
    /// session history loads. See issues #267/#268/#76.
    pub(in crate::tui::app) fn has_pending_startup_submission(&self) -> bool {
        self.submit_input_on_startup
            && (!self.input.trim().is_empty() || !self.pending_images.is_empty())
    }

    /// Folds this turn's guardrail-stop flag into the consecutive counter.
    /// Call once per finished turn, before scheduling automatic follow-ups.
    /// Returns true when automatic continuation (auto-poke/overnight poke)
    /// must stop because the provider keeps refusing: a guardrail refusal is
    /// deterministic for the same request, so re-poking loops forever
    /// (observed live as one refused API call per auto-poke, every ~7s).
    pub(in crate::tui::app) fn guardrail_stops_exhausted_at_turn_end(&mut self) -> bool {
        let stopped = std::mem::take(&mut self.turn_guardrail_stopped);
        if !stopped {
            self.consecutive_guardrail_stops = 0;
            return false;
        }
        self.consecutive_guardrail_stops = self.consecutive_guardrail_stops.saturating_add(1);
        self.consecutive_guardrail_stops >= Self::GUARDRAIL_STOP_MAX_CONSECUTIVE
    }

    /// Disarm auto-poke and overnight poke after repeated guardrail refusals
    /// and tell the user why, instead of silently re-sending the refused
    /// request on every turn end.
    pub(in crate::tui::app) fn stop_auto_continuation_after_guardrail(&mut self) {
        let had_overnight = self.overnight_auto_poke.take().is_some();
        if !self.auto_poke_incomplete_todos && !had_overnight {
            return;
        }
        let cleared = super::super::commands::disable_auto_poke(self);
        crate::logging::warn(&format!(
            "Stopping auto-poke after {} consecutive provider guardrail stops (cleared {} queued poke message(s), overnight={})",
            self.consecutive_guardrail_stops, cleared, had_overnight
        ));
        self.push_display_message(DisplayMessage::system(format!(
            "🛑 The provider refused {} turns in a row, so we stopped poking. The same request will keep getting refused. Rephrase or narrow the task, then /poke to resume.",
            self.consecutive_guardrail_stops
        )));
        self.set_status_notice("Poke stopped: provider guardrail");
    }

    /// Turn-end entry point for automatic continuations. Applies the
    /// guardrail circuit breaker first, then tries auto-poke and overnight
    /// poke scheduling. Returns true when a follow-up was queued.
    pub(in crate::tui::app) fn schedule_turn_end_followups(&mut self) -> bool {
        self.schedule_turn_end_followups_after_response(false)
    }

    pub(in crate::tui::app) fn schedule_turn_end_followups_after_response(
        &mut self,
        final_response_delivered: bool,
    ) -> bool {
        // Playback observes recorded turns. It must never create new work from
        // the current machine's todos, guardrails, or overnight configuration.
        if self.is_replay {
            return false;
        }
        // A deliberate empty reply did no work, so it is no campaign turn.
        if self.streaming.response_output.no_reply() {
            return false;
        }
        // SSH campaign state and todo reads belong to the remote daemon.
        // A local daemon still uses the explicit TUI overnight campaign below,
        // separately from daemon-owned ordinary todo continuation.
        if crate::tui::is_ssh_remote() {
            return false;
        }
        if self.guardrail_stops_exhausted_at_turn_end() {
            self.stop_timed_loop();
            if !self.auto_poke_incomplete_todos && self.overnight_auto_poke.is_none() {
                self.show_local_poke_skip("the provider repeatedly refused the request");
            }
            self.stop_auto_continuation_after_guardrail();
            return false;
        }
        // A handoff owns this idle boundary. Queuing a local continuation here
        // makes its dispatch safety check see new unsent work and cancel the
        // transfer, even though the user did not submit anything else.
        if self.cloud_handoff_blocks_work() {
            self.show_local_poke_skip("a cloud handoff is in progress");
            return false;
        }
        // The user's own next prompt goes first. A poke queued now would be
        // merged into it (or sent ahead of it) after an Esc redirect.
        if self.has_pending_user_followup() {
            self.show_local_poke_skip("your queued message goes first");
            return false;
        }
        if self.timed_loop.is_some() {
            if !final_response_delivered || self.all_open_todos_are_paused() {
                self.stop_timed_loop();
            } else {
                return self.queue_loop_turn();
            }
        }
        if self.is_remote {
            // Ordinary todo follow-ups belong to the daemon. Explicit local
            // /overnight campaigns retain their independent scheduler until
            // campaign ownership is migrated as well.
            return self.schedule_overnight_poke_followup_if_needed();
        }
        if self.poke_timing.guard.stopped(&self.session.messages) {
            self.push_display_message(DisplayMessage::system(crate::todo::TOOL_FREE_POKE_NOTICE));
            return false;
        }
        self.schedule_auto_poke_followup_after_response(final_response_delivered)
            || (!self.all_open_todos_are_paused()
                && self.schedule_overnight_poke_followup_if_needed())
    }

    pub(in crate::tui::app) fn schedule_queued_dispatch_after_interrupt(&mut self) {
        self.streaming.response_output.reset();
        if self.has_queued_followups() {
            self.pending_queued_dispatch = true;
        }
    }
}
