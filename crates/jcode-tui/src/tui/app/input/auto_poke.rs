// Purpose: Evaluate local todo gates and queue continuation prompts when progress is incomplete.
// Invariants: Respect user work, replay and SSH boundaries and cap repeated attempts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke/todos.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/auto_recovery.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/ssh_loop_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/completion_gates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/ownership_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop/commands.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn has_queued_followups(&self) -> bool {
        self.interleave_message.is_some()
            || !self.queued_messages.is_empty()
            || !self.hidden_queued_system_messages.is_empty()
            || self.has_pending_cloud_recovery()
    }

    pub(super) fn show_local_poke_skip(&mut self, reason: &str) {
        // Connected clients receive the daemon's decision. Playback never
        // consults live todo state or adds notices to a recorded turn.
        if !self.is_remote && !self.is_replay && !crate::tui::is_ssh_remote() {
            let open = super::super::commands::incomplete_poke_todos(self);
            if !open.is_empty() {
                self.push_display_message(DisplayMessage::system(format!(
                    "Auto-poke skipped: {reason}."
                )));
            }
        }
    }

    #[cfg(test)]
    pub(in crate::tui::app) fn schedule_auto_poke_followup_if_needed(&mut self) -> bool {
        self.schedule_auto_poke_followup_after_response(false)
    }

    pub(super) fn schedule_auto_poke_followup_after_response(
        &mut self,
        final_response_delivered: bool,
    ) -> bool {
        if self.is_replay {
            return false;
        }
        if self.is_remote || crate::tui::is_ssh_remote() {
            return false;
        }
        // Completion is visible even with /poke off, and never needs another
        // model turn merely to show the plan's remaining weaknesses.
        self.refresh_completed_todo_report(true);
        // Report display remains independent of the optional model follow-up.
        let observation_session_id = self
            .remote_session_id
            .as_deref()
            .unwrap_or_else(|| self.session_id());
        if !crate::config::config().features.todo_gate_digest {
            let _ = crate::todo::clear_gate_observations(observation_session_id);
        }

        // The completion-gate circuit breaker clears auto_poke_incomplete_todos,
        // and it can only trip while every todo is complete, so the restore in
        // the all-complete branch never runs for an agent that adds open work
        // straight afterwards. Re-arm before the guard below, otherwise one
        // breaker trip silences auto-poke for the rest of the session.
        let todos = super::super::commands::poke_todos(self);
        let has_open_work = todos
            .iter()
            .any(super::super::commands::is_incomplete_poke_todo);
        if self.auto_poke_default_on && has_open_work {
            self.auto_poke_incomplete_todos = true;
        }
        let unavailable = if !self.auto_poke_incomplete_todos {
            Some("auto-poke is off. Use /poke on to enable it")
        } else if self.pending_turn {
            Some("another turn is pending")
        } else if self.pending_queued_dispatch || self.has_queued_followups() {
            Some("a follow-up is already queued")
        } else {
            None
        };
        if let Some(reason) = unavailable {
            if has_open_work {
                self.push_display_message(DisplayMessage::system(format!(
                    "Auto-poke skipped: {reason}."
                )));
            }
            return false;
        }

        let todo_session_id = self
            .remote_session_id
            .as_deref()
            .unwrap_or(&self.session.id)
            .to_string();
        let goals = crate::todo::load_goals(&todo_session_id).unwrap_or_default();
        let mut incomplete = Vec::new();
        let mut blockers = Vec::new();
        for todo in todos
            .iter()
            .filter(|t| super::super::commands::is_incomplete_poke_todo(t))
        {
            let reason = if let Some(auth) = todo
                .requires_user_auth
                .as_ref()
                .filter(|_| crate::todo::todo_requires_user_auth(todo))
            {
                Some(format!("needs your authorization: {}", auth.reason.trim()))
            } else if let Some(worker) = todo.assigned_to.as_deref().filter(|worker| {
                *worker != todo_session_id
                    && self.remote_swarm_members.iter().any(|member| {
                        member.session_id == *worker
                            && jcode_tui_render::swarm_gallery::is_active_status(&member.status)
                    })
            }) {
                Some(format!("worker {worker} is running"))
            } else if let Some(reason) = crate::todo::todo_cannot_complete_reason(todo, &goals) {
                Some(format!("goal cannot be completed: {reason}"))
            } else {
                todo.waiting_on
                    .iter()
                    .find(|task| {
                        self.running_todo_await_dependency(task)
                            || self.running_todo_background_dependency(task).is_some()
                    })
                    .map(|task| format!("waiting for running task {task}"))
            };
            if let Some(reason) = reason {
                blockers.push(format!("{}: {reason}", todo.content));
            } else {
                incomplete.push(todo.clone());
            }
        }
        let delivery_message = incomplete
            .is_empty()
            .then(|| crate::todo::undelivered_goal_message(&todos, &goals))
            .flatten();
        if delivery_message.is_none()
            && incomplete.is_empty()
            && todos
                .iter()
                .any(super::super::commands::is_incomplete_poke_todo)
        {
            // User-only blockers and live waits are neither resistance nor
            // completion. Do not spend work or assessment review budgets.
            self.last_auto_poke_fingerprint = None;
            self.auto_poke_attempts = 0;
            self.peer_poke_fingerprint = None;
            self.push_display_message(DisplayMessage::system(format!(
                "Auto-poke skipped: {}",
                blockers.join(". ")
            )));
            return false;
        }
        let plan = crate::todo::load_plan(&todo_session_id).unwrap_or_default();
        let todo_fingerprint =
            serde_json::to_string(&(&todo_session_id, &todos, &plan, &goals)).ok();
        if self.final_response_todo_fingerprint.is_some() {
            if self.final_response_todo_fingerprint == todo_fingerprint {
                if has_open_work {
                    self.push_display_message(DisplayMessage::system(
                        "Auto-poke skipped: the final response already covered this unchanged todo state.",
                    ));
                }
                // Check before timed reviews too: elapsed time alone does not
                // start a new todo cycle.
                return false;
            }
            self.final_response_todo_fingerprint = None;
            self.todo_final_response_requested = false;
            self.todo_gate_digest_delivered = false;
            self.todo_completion_gate_attempts = 0;
            self.todo_confidence_spike_challenged = false;
            self.last_todo_ownership_fingerprint = None;
        }
        let quality_reviews_enabled = crate::config::config().features.todo_gate_digest;
        if quality_reviews_enabled
            && !todos.is_empty()
            && crate::todo::take_long_session_review_if_due(&todo_session_id).unwrap_or(false)
        {
            self.push_display_message(DisplayMessage::system(
                "🔍 Rechecking the plan and assessments after extended work...",
            ));
            self.queued_messages
                .push(crate::todo::TODO_LONG_SESSION_REVIEW_MESSAGE.to_string());
            self.pending_queued_dispatch = true;
            return true;
        }
        if incomplete.is_empty() {
            // Completing or removing a todo list ends the prior poke cycle. If
            // equivalent work appears later, it is a new cycle and deserves
            // one fresh nudge rather than being mistaken for the old stall.
            self.last_auto_poke_fingerprint = None;
            self.auto_poke_attempts = 0;
            self.peer_poke_fingerprint = None;
            if todos.is_empty() && delivery_message.is_none() {
                // No todo list exists yet for this session. Auto-poke is armed
                // by default (`features.auto_poke`), so disarming here would
                // silently kill the feature for the whole session after the
                // very first todo-free turn: every later turn that *does*
                // leave incomplete todos would never be poked. Stay armed and
                // simply do nothing this turn.
                crate::logging::info("AUTO_POKE_DECISION action=idle reason=no_todos incomplete=0");
                self.todo_final_response_requested = false;
                self.todo_completion_gate_attempts = 0;
                self.last_todo_ownership_fingerprint = None;
                self.todo_gate_digest_delivered = false;
                return false;
            }
            if crate::config::config().features.todo_gate_digest {
                let observations =
                    crate::todo::load_gate_observations(&todo_session_id).unwrap_or_default();
                let _ = crate::todo::clear_gate_observations(&todo_session_id);
                if !self.todo_gate_digest_delivered
                    && let Some(message) =
                        crate::todo::build_gate_digest(&observations, &plan, &goals)
                {
                    self.todo_gate_digest_delivered = true;
                    self.push_display_message(DisplayMessage::system(
                        "🔍 Double-checking this turn's weak points...",
                    ));
                    self.queued_messages.push(message);
                    self.pending_queued_dispatch = true;
                    return true;
                }
            }
            let ownership_needs_followup = delivery_message.is_some()
                || (quality_reviews_enabled
                    && !crate::todo::completed_groups_have_sufficient_delivery(&todos, &goals));
            let gate_budget_left =
                self.todo_completion_gate_attempts < Self::TODO_COMPLETION_GATE_MAX_ATTEMPTS;
            let ownership_message = delivery_message.unwrap_or_else(|| {
                crate::todo::build_todo_ownership_continuation_message(&todos, &goals)
            });
            // Only a different actionable gap merits another ownership turn.
            // Reworded evidence, confidence updates and descriptive assessment
            // changes must not re-arm a nudge the agent already received.
            let ownership_fingerprint =
                serde_json::to_string(&(&todo_session_id, &ownership_message)).ok();
            if ownership_needs_followup
                && ownership_fingerprint.is_some()
                && self.last_todo_ownership_fingerprint == ownership_fingerprint
            {
                // The agent has already had a chance to address this exact
                // assessment. Leave the honest scores intact and stop, rather
                // than buying another turn that only repeats the final answer.
                // Do not fall through to the successful-completion handoff.
                crate::logging::info(
                    "AUTO_POKE_DECISION action=idle reason=unchanged_ownership_assessment",
                );
                if has_open_work {
                    self.push_display_message(DisplayMessage::system(
                        "Auto-poke skipped: the delivery gap is unchanged after the previous reminder.",
                    ));
                }
                return false;
            }
            if ownership_needs_followup && gate_budget_left {
                self.last_todo_ownership_fingerprint = ownership_fingerprint;
                self.todo_completion_gate_attempts =
                    self.todo_completion_gate_attempts.saturating_add(1);
                crate::telemetry::record_todo_gate(crate::telemetry::TodoGateKind::Ownership);
                self.push_display_message(DisplayMessage::system(
                    "🔍 Checking end-to-end ownership before finishing...",
                ));
                self.queued_messages.push(ownership_message);
                self.pending_queued_dispatch = true;
                return true;
            }
            let confidence_summary = super::super::commands::todo_confidence_summary(&todos);
            let needs_spike_challenge = quality_reviews_enabled
                && confidence_summary.confidence_spike_detected
                && !self.todo_confidence_spike_challenged;
            // Goals that document why validation stopped exempt their todos:
            // asking again cannot change an exhausted constraint.
            let validation_targets = crate::todo::todos_needing_validation(&todos, &goals);
            let needs_validation = quality_reviews_enabled
                && confidence_summary.completion_confidence_needs_validation
                && !validation_targets.is_empty();
            if (needs_validation || needs_spike_challenge) && gate_budget_left {
                self.todo_completion_gate_attempts =
                    self.todo_completion_gate_attempts.saturating_add(1);
                let notice = if needs_validation {
                    crate::telemetry::record_todo_gate(crate::telemetry::TodoGateKind::Completion);
                    "🔍 Double-checking confidence for you..."
                } else {
                    self.todo_confidence_spike_challenged = true;
                    crate::telemetry::record_todo_gate(
                        crate::telemetry::TodoGateKind::ConfidenceSpike,
                    );
                    "🔍 Double-checking confidence jumps..."
                };
                self.push_display_message(DisplayMessage::system(notice));
                // User-role content: reminder-only turns read as empty user
                // messages and models answer instead of re-validating.
                let summary = if needs_validation {
                    crate::todo::build_todo_validation_continuation_message(&validation_targets)
                } else {
                    crate::todo::build_todo_confidence_spike_continuation_message(&todos)
                };
                self.queued_messages.push(summary);
                self.pending_queued_dispatch = true;
                return true;
            }
            if (ownership_needs_followup || needs_validation || needs_spike_challenge)
                && !gate_budget_left
            {
                // The gate keeps failing but the model is no longer making
                // progress on it. Nudging again would loop forever, burning an
                // API call per turn (observed live: an unattended session
                // resent the same continuation every ~5s). Stop the cycle and
                // surface the stall instead.
                crate::logging::warn(&format!(
                    "Todo completion gate exhausted after {} attempts; stopping auto-poke to avoid an infinite continuation loop",
                    self.todo_completion_gate_attempts
                ));
                self.push_display_message(DisplayMessage::system(
                    "⚠️ We nudged the agent several times but its validation still isn't holding up. We stopped poking; review the remaining todos yourself.",
                ));
                self.auto_poke_incomplete_todos = false;
                self.todo_confidence_spike_challenged = false;
                self.todo_completion_gate_attempts = 0;
                self.todo_gate_digest_delivered = false;
                self.pending_queued_dispatch = false;
                return false;
            }
            // Cycle finished cleanly. When auto-poke is the configured default
            // it stays armed so the next batch of work is covered too; only an
            // explicit /poke off (or a circuit breaker above) disarms it.
            self.auto_poke_incomplete_todos = self.auto_poke_default_on;
            // A finished cycle re-arms the review for whatever work comes next;
            // without this a session could only ever deliver one digest.
            self.todo_gate_digest_delivered = false;
            self.todo_completion_gate_attempts = 0;
            if !self.todo_final_response_requested {
                self.todo_final_response_requested = true;
                self.final_response_todo_fingerprint = todo_fingerprint;
                // The ordinary answer already wrapped up this work. Keep the
                // completed fingerprint latched, but do not buy another turn
                // merely to repeat it. Quality gates above still run normally.
                if final_response_delivered {
                    crate::logging::info(
                        "AUTO_POKE_DECISION action=idle reason=final_response_already_delivered",
                    );
                    return false;
                }
                self.queued_messages
                    .push(crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string());
                self.pending_queued_dispatch = true;
                return true;
            }
            self.pending_queued_dispatch = false;
            return false;
        }

        let poke_message = super::super::commands::build_poke_message(&incomplete);
        self.todo_final_response_requested = false;
        // Open work begins a new completion cycle. Keep the prior spike check
        // latched until this point so the synthetic final-response turn cannot
        // retrigger the same evidence gate against unchanged completed todos.
        self.todo_gate_digest_delivered = false;
        self.todo_confidence_spike_challenged = false;
        self.last_todo_ownership_fingerprint = None;
        let fingerprint =
            serde_json::to_string(&incomplete).unwrap_or_else(|_| poke_message.clone());
        // A peer window owns continuation for this unchanged state.
        if self.peer_poke_fingerprint.as_ref() == Some(&fingerprint) {
            return false;
        }
        self.peer_poke_fingerprint = None;
        if self.last_auto_poke_fingerprint.as_ref() != Some(&fingerprint) {
            self.auto_poke_attempts = 0;
        }
        if self.auto_poke_attempts >= crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS {
            crate::logging::info(&format!(
                "AUTO_POKE_DECISION action=idle reason=unchanged_todos incomplete={}",
                incomplete.len()
            ));
            self.push_display_message(DisplayMessage::system(format!(
                "Auto-poke skipped: open todos are unchanged after {} automatic retries.",
                self.auto_poke_attempts
            )));
            return false;
        }

        self.auto_poke_attempts += 1;
        self.push_display_message(DisplayMessage::system(
            crate::todo::followup::incomplete_poke_notice(
                incomplete.len(),
                self.auto_poke_attempts,
            ),
        ));
        // Auto-poke previously had no log trail, so a continuation that was
        // queued but never dispatched looked identical in the logs to a silent
        // model. Emit a decision line on every arm so the queue -> send handoff
        // can be correlated with "Sending queued continuation message".
        crate::logging::info(&format!(
            "AUTO_POKE_DECISION action=queue_continuation incomplete={} queued_before={} is_processing={} pending_turn={}",
            incomplete.len(),
            self.queued_messages.len(),
            self.is_processing,
            self.pending_turn,
        ));
        // Open todos mean the model is still iterating; completion-gate
        // exhaustion should only trip when the gate itself stops moving.
        self.todo_completion_gate_attempts = 0;
        self.last_auto_poke_fingerprint = Some(fingerprint);
        self.queued_messages.push(poke_message);
        self.pending_queued_dispatch = true;
        true
    }

    /// Fingerprint of the current open todos, matching the one auto-poke
    /// records when it nudges, so a poke sent elsewhere can be credited here.
    pub(in crate::tui::app) fn current_incomplete_poke_fingerprint(&self) -> Option<String> {
        let incomplete: Vec<_> = super::super::commands::poke_todos(self)
            .into_iter()
            .filter(super::super::commands::is_incomplete_poke_todo)
            .filter(|todo| !self.todo_is_paused_for_auto_followup(todo))
            .collect();
        if incomplete.is_empty() {
            return None;
        }
        serde_json::to_string(&incomplete).ok()
    }
}
