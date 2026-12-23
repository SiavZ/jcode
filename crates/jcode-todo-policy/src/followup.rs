// Purpose: Choose actionable retries, optional quality reviews, delivery reminders or final handoff for a session.
// Invariants: Respect opt-out, running dependencies and unchanged-work budgets. A delivered final response latches until task state changes.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/throughput.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/completion.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// └── crates/jcode-todo-policy/src/lib.rs
//! Turn-end follow-up policy: auto-poke and the todo quality gates.
//!
//! This state machine decides, after a model turn ends, what (if anything)
//! should run next: incomplete-todo pokes, the one-shot long-session review,
//! ownership, completion-confidence and confidence-spike checks, and the final
//! response handoff. The daemon owns it for connected sessions, so clients must
//! not independently dispatch these follow-ups. Standalone embeddings may use
//! the same pure policy when they own their agent runtime.
//!
//! Callers load a [`TodoSnapshot`], call [`FollowUpPolicy::decide`], run the
//! returned message, and apply [`TodoEffects`] before deciding again.

mod state;
pub use crate::quality::{
    goal_cannot_complete, is_incomplete_todo, todo_cannot_complete_reason,
    todo_goal_cannot_complete, todo_requires_user_auth, todo_waits_on_running_task,
};
use crate::{
    TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE, TODO_LONG_SESSION_REVIEW_MESSAGE, TodoGoal, TodoItem,
    TodoPlan, build_actionable_poke_message_with_notes,
    build_todo_confidence_spike_continuation_message, build_todo_ownership_continuation_message,
    completed_groups_have_sufficient_delivery,
};
use serde::{Deserialize, Serialize};
pub use state::*;

/// Gate turns allowed per completion cycle before the policy gives up rather
/// than loop on a gate the model is no longer making progress on.
pub const MAX_GATE_ATTEMPTS: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowUpKind {
    IncompleteTodos,
    LongSessionReview,
    GateDigest,
    Ownership,
    CompletionValidation,
    ConfidenceSpike,
    FinalResponse,
}

/// A synthetic continuation to send as the next user-role message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowUp {
    pub kind: FollowUpKind,
    /// Model-facing text. Recognized by `is_auto_poke_message`.
    pub message: String,
    /// Short user-facing notice describing what happened. Empty for a silent
    /// final-response handoff.
    pub notice: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub follow_up: Option<FollowUp>,
    /// A user-facing notice with no follow-up (for example, a circuit breaker).
    pub notice: Option<String>,
    pub effects: TodoEffects,
}

impl Decision {
    fn send(kind: FollowUpKind, message: String, notice: impl Into<String>) -> Self {
        Self {
            follow_up: Some(FollowUp {
                kind,
                message,
                notice: notice.into(),
            }),
            ..Self::default()
        }
    }

    fn skipped(reason: impl std::fmt::Display) -> Self {
        Self {
            notice: Some(format!("Auto-poke skipped: {reason}")),
            ..Self::default()
        }
    }

    fn with_effects(mut self, effects: TodoEffects) -> Self {
        self.effects = effects;
        self
    }
}

type CanonicalTodoWork = Vec<(String, String, Option<String>, String)>;

/// Per-session follow-up state. Keep one per session and reuse it across turns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUpPolicy {
    armed: bool,
    default_on: bool,
    final_response_requested: bool,
    final_response_fingerprint: Option<(Vec<TodoItem>, TodoPlan, Vec<TodoGoal>)>,
    gate_attempts: u8,
    spike_challenged: bool,
    last_ownership_fingerprint: Option<String>,
    #[serde(default)]
    last_ownership_work: Option<CanonicalTodoWork>,
    incomplete_budget: IncompleteTodoBudget,
    gate_digest_enabled: bool,
    gate_digest_delivered: bool,
}

fn canonical_todo_work(todos: &[TodoItem]) -> CanonicalTodoWork {
    let mut items: Vec<_> = todos
        .iter()
        .map(|todo| {
            (
                todo.id.clone(),
                todo.content.clone(),
                crate::normalized_group(todo.group.as_deref()),
                todo.status.clone(),
            )
        })
        .collect();
    items.sort();
    items
}

impl FollowUpPolicy {
    /// `enabled` is the configured default (`features.auto_poke`).
    pub fn new(enabled: bool) -> Self {
        Self {
            armed: enabled,
            default_on: enabled,
            ..Self::default()
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.armed || self.default_on
    }

    /// Configure `features.todo_gate_digest` (default false). This explicitly
    /// opts into all automatic quality reviews, including legacy confidence,
    /// ownership, and long-session gates. Incomplete-work pokes are independent.
    /// Changing this does not reset the current cycle.
    pub fn set_gate_digest_enabled(&mut self, enabled: bool) {
        self.gate_digest_enabled = enabled;
    }

    /// `/poke on`: arm, restore default-on re-arming, and start a fresh cycle.
    pub fn enable(&mut self) {
        self.default_on = true;
        self.armed = true;
        self.reset_cycle();
    }

    /// `/poke off` or a circuit breaker that must stick for the session.
    pub fn disable(&mut self) {
        self.default_on = false;
        self.armed = false;
        self.reset_cycle();
    }

    /// Forget per-cycle progress without changing whether poking is enabled.
    /// Call when the user cancels or a turn fails.
    pub fn reset_cycle(&mut self) {
        let enabled = self.default_on;
        let armed = self.armed;
        let gate_digest_enabled = self.gate_digest_enabled;
        *self = Self::new(enabled);
        self.armed = armed;
        self.gate_digest_enabled = gate_digest_enabled;
    }

    /// Decide the next follow-up after a turn ended. The caller must already
    /// have checked that no user prompt or other follow-up is pending.
    pub fn decide(&mut self, snapshot: &TodoSnapshot) -> Decision {
        self.decide_after_turn(snapshot, false)
    }

    /// Decide after a turn, suppressing only the final-response handoff when
    /// that turn already delivered a final response. All work and quality
    /// gates still run, and clean completion is latched for this todo state.
    pub fn decide_after_turn(
        &mut self,
        snapshot: &TodoSnapshot,
        final_response_delivered: bool,
    ) -> Decision {
        let todos = &snapshot.todos;
        let goals = &snapshot.goals;
        // A circuit breaker clears `armed` while every todo is complete. Re-arm
        // for new open work, or one trip silences poking for the session.
        if self.default_on && todos.iter().any(is_incomplete_todo) {
            self.armed = true;
        }
        if !self.armed && todos.iter().any(is_incomplete_todo) {
            return Decision::skipped("auto-poke is off. Use /poke on to enable it.");
        }
        if !self.armed {
            return Decision::default();
        }

        let fingerprint = Some((todos.clone(), snapshot.plan.clone(), goals.clone()));
        if self.final_response_fingerprint.is_some() {
            if self.final_response_fingerprint == fingerprint {
                // Neither elapsed time nor a stale observation starts a new
                // cycle; only a todo change does.
                return Decision::default();
            }
            self.final_response_fingerprint = None;
            self.final_response_requested = false;
            self.gate_attempts = 0;
            self.spike_challenged = false;
            self.gate_digest_delivered = false;
            self.last_ownership_fingerprint = None;
            self.last_ownership_work = None;
        }

        let incomplete: Vec<&TodoItem> = todos.iter().filter(|t| is_incomplete_todo(t)).collect();
        let mut actionable = Vec::new();
        let mut blockers = Vec::new();
        for &todo in &incomplete {
            let reason = if let Some(auth) = todo
                .requires_user_auth
                .as_ref()
                .filter(|_| todo_requires_user_auth(todo))
            {
                format!("needs your authorization: {}", auth.reason.trim())
            } else if snapshot.defer_worker_lanes && crate::stages::lane_requests_worker(todo) {
                "waiting for lane assignment".to_string()
            } else if let Some(worker) = todo
                .assigned_to
                .as_ref()
                .filter(|id| snapshot.running_workers.contains(id))
            {
                format!("worker {worker} is running")
            } else if let Some(reason) = todo_cannot_complete_reason(todo, goals) {
                format!("goal cannot be completed: {reason}")
            } else if let Some(task) = todo
                .waiting_on
                .iter()
                .find(|id| snapshot.running_background_tasks.contains(id))
            {
                format!("waiting for running task {task}")
            } else {
                actionable.push(todo);
                continue;
            };
            blockers.push(format!("{}: {reason}", todo.content));
        }
        let delivery_message = if actionable.is_empty() {
            crate::undelivered_goal_message(todos, goals)
        } else {
            None
        };
        if !incomplete.is_empty() && actionable.is_empty() && delivery_message.is_none() {
            // Waiting is not resistance or completion. A completion wake will
            // re-enter the policy with fresh runtime facts and a fresh budget.
            self.incomplete_budget = IncompleteTodoBudget::default();
            return Decision::skipped(blockers.join(". "));
        }

        if self.gate_digest_enabled && !todos.is_empty() && snapshot.long_session_review_due {
            return Decision::send(
                FollowUpKind::LongSessionReview,
                TODO_LONG_SESSION_REVIEW_MESSAGE.to_string(),
                "🔍 Rechecking the plan and assessments after extended work...",
            )
            .with_effects(TodoEffects {
                mark_long_session_review_delivered: true,
                ..TodoEffects::default()
            });
        }

        if !actionable.is_empty() {
            // Balance is judged on the whole plan, not just the actionable subset.
            let balance = crate::throughput::imbalance_nudge(&snapshot.todos);
            let notes: Vec<String> = balance.into_iter().collect();
            return self.poke_incomplete(&actionable, &notes);
        }

        // Completing or removing the list ends the prior poke cycle.
        self.incomplete_budget = IncompleteTodoBudget::default();
        if todos.is_empty() && delivery_message.is_none() {
            // Stay armed: a todo-free turn must not disable poking for later
            // turns that do leave work open.
            self.final_response_requested = false;
            self.gate_attempts = 0;
            self.last_ownership_fingerprint = None;
            self.last_ownership_work = None;
            self.gate_digest_delivered = false;
            return Decision::default();
        }

        // Observations are diagnostic by default. Explicit opt-in allows one
        // aggregate reminder before the existing completion gates.
        let effects = TodoEffects {
            clear_gate_observations: !snapshot.gate_observations.is_empty(),
            ..TodoEffects::default()
        };
        if self.gate_digest_enabled
            && !self.gate_digest_delivered
            && let Some(message) =
                crate::build_gate_digest(&snapshot.gate_observations, &snapshot.plan, goals)
        {
            self.gate_digest_delivered = true;
            return Decision::send(
                FollowUpKind::GateDigest,
                message,
                "🔍 Double-checking this turn's weak points...",
            )
            .with_effects(effects);
        }

        let ownership_needs_followup = delivery_message.is_some()
            || (self.gate_digest_enabled
                && !completed_groups_have_sufficient_delivery(todos, goals));
        let ownership_work = canonical_todo_work(todos);
        let todo_work_progressed = self
            .last_ownership_work
            .as_ref()
            .is_some_and(|previous| previous != &ownership_work);
        if ownership_needs_followup && todo_work_progressed {
            // New todo work was completed since the last ownership poke; treat
            // this as forward progress rather than a stall on the same gap.
            self.last_ownership_fingerprint = None;
            self.gate_attempts = 0;
        }
        let gate_budget_left = self.gate_attempts < MAX_GATE_ATTEMPTS;
        let ownership_message = delivery_message
            .unwrap_or_else(|| build_todo_ownership_continuation_message(todos, goals));
        let ownership_fingerprint = Some(ownership_message.clone());
        if ownership_needs_followup && self.last_ownership_fingerprint == ownership_fingerprint {
            // Already asked about this exact gap: keep the honest assessment
            // and stop rather than buy a turn that repeats the final answer.
            return if incomplete.is_empty() {
                Decision::default()
            } else {
                Decision::skipped("the delivery gap is unchanged after the previous reminder.")
            }
            .with_effects(effects);
        }
        if ownership_needs_followup && gate_budget_left {
            self.last_ownership_fingerprint = ownership_fingerprint;
            self.last_ownership_work = Some(ownership_work);
            self.gate_attempts = self.gate_attempts.saturating_add(1);
            return Decision::send(
                FollowUpKind::Ownership,
                ownership_message,
                "🔍 Checking end-to-end ownership before finishing...",
            )
            .with_effects(effects);
        }

        let summary = ConfidenceSummary::of(todos);
        let needs_spike_challenge =
            self.gate_digest_enabled && summary.spike_detected && !self.spike_challenged;
        // Goals that document why validation stopped exempt their todos:
        // asking again cannot change an exhausted constraint.
        let validation_targets = crate::todos_needing_validation(todos, goals);
        let needs_validation = self.gate_digest_enabled && !validation_targets.is_empty();
        if (needs_validation || needs_spike_challenge) && gate_budget_left {
            self.gate_attempts = self.gate_attempts.saturating_add(1);
            let decision = if needs_validation {
                Decision::send(
                    FollowUpKind::CompletionValidation,
                    crate::build_todo_validation_continuation_message(&validation_targets),
                    "🔍 Double-checking confidence for you...",
                )
            } else {
                self.spike_challenged = true;
                Decision::send(
                    FollowUpKind::ConfidenceSpike,
                    build_todo_confidence_spike_continuation_message(todos),
                    "🔍 Double-checking confidence jumps...",
                )
            };
            return decision.with_effects(effects);
        }
        if (ownership_needs_followup || needs_validation || needs_spike_challenge)
            && !gate_budget_left
        {
            // The gate keeps failing without progress. Nudging again would
            // loop forever, so stop and surface the stall.
            self.armed = false;
            self.spike_challenged = false;
            self.gate_attempts = 0;
            return Decision {
                notice: Some(
                    "⚠️ We nudged the agent several times but its validation still isn't holding up. We stopped poking; review the remaining todos yourself."
                        .to_string(),
                ),
                ..Decision::default()
            }
            .with_effects(effects);
        }

        // Cycle finished cleanly.
        self.armed = self.default_on;
        self.gate_attempts = 0;
        if !self.final_response_requested {
            self.final_response_requested = true;
            self.final_response_fingerprint = fingerprint;
            if final_response_delivered {
                return Decision {
                    effects,
                    ..Decision::default()
                };
            }
            return Decision::send(
                FollowUpKind::FinalResponse,
                TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string(),
                String::new(),
            )
            .with_effects(effects);
        }
        Decision::default().with_effects(effects)
    }

    fn poke_incomplete(&mut self, incomplete: &[&TodoItem], notes: &[String]) -> Decision {
        self.final_response_requested = false;
        // Open work begins a new completion cycle.
        self.gate_digest_delivered = false;
        self.spike_challenged = false;
        self.last_ownership_fingerprint = None;
        self.last_ownership_work = None;
        let todos: Vec<_> = incomplete.iter().map(|todo| (*todo).clone()).collect();
        let message = build_actionable_poke_message_with_notes(&todos, notes);
        if !self.incomplete_budget.allow_follow_up(&todos) {
            // Stop after repeated automatic retries without progress. Keep the
            // configured enablement so changed work can start a fresh budget.
            return Decision::skipped(format!(
                "open todos are unchanged after {INCOMPLETE_TODO_MAX_ATTEMPTS} automatic retries."
            ));
        }
        // Open todos mean the model is iterating; gate exhaustion only trips
        // when the gate itself stops moving.
        self.gate_attempts = 0;
        let count = incomplete.len();
        Decision::send(
            FollowUpKind::IncompleteTodos,
            message,
            incomplete_poke_notice(count, self.incomplete_budget.attempts_used()),
        )
    }
}

#[cfg(test)]
#[path = "followup_tests.rs"]
mod tests;
