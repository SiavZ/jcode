// Purpose: Represent snapshot facts and effects, track unchanged open work and summarize completed confidence by priority.
// Invariants: Compare ordered content and status pairs, reset unreadable legacy fingerprints and omit empty worker state on the wire.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/tests.rs
// └── crates/jcode-tui/src/tui/ui_tests/release_screenshots.rs
use crate::digest::GateObservation;
use crate::quality::{
    completion_confidence_passes, is_incomplete_todo, spike_completed_todos,
    todo_status_is_completed,
};
use jcode_task_types::{ConfidenceState, TodoGoal, TodoItem, TodoPlan};
use serde::{Deserialize, Serialize};

/// Automatic incomplete-todo follow-ups allowed for one unchanged open state.
// Retain the fork's three-attempt ceiling for unchanged automatic work.
pub const INCOMPLETE_TODO_MAX_ATTEMPTS: u8 = 3;

/// Visible only for pokes that consume the unchanged-work retry budget.
pub fn incomplete_poke_notice(count: usize, attempts_used: u8) -> String {
    let countdown = retry_countdown(attempts_used);
    format!(
        "👉 {count} incomplete todo{}. {countdown} /poke off to stop.",
        if count == 1 { "" } else { "s" }
    )
}

fn retry_countdown(attempts_used: u8) -> String {
    let left = INCOMPLETE_TODO_MAX_ATTEMPTS.saturating_sub(attempts_used);
    format!(
        "Auto-poke {attempts_used}/{INCOMPLETE_TODO_MAX_ATTEMPTS}: {left} left if todos stay unchanged."
    )
}

fn lenient_fingerprint<'de, D>(deserializer: D) -> Result<Option<Vec<(String, String)>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or(None))
}

/// Shared retry budget for clients that handle their own turn-end loop.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncompleteTodoBudget {
    /// Legacy shapes (e.g. full `TodoItem` objects from older builds) decode
    /// as `None`, which only resets the retry budget instead of failing the
    /// whole persisted loop state.
    #[serde(default, deserialize_with = "lenient_fingerprint")]
    fingerprint: Option<Vec<(String, String)>>,
    attempts: u8,
}

impl IncompleteTodoBudget {
    pub fn countdown(&self) -> String {
        retry_countdown(self.attempts)
    }

    pub fn attempts_used(&self) -> u8 {
        self.attempts
    }

    /// Consume an incomplete follow-up attempt. Completed/empty lists clear
    /// the cycle and return true so unrelated completion gates can proceed.
    pub fn allow_follow_up(&mut self, todos: &[TodoItem]) -> bool {
        let incomplete: Vec<_> = todos
            .iter()
            .filter(|todo| is_incomplete_todo(todo))
            .collect();
        if incomplete.is_empty() {
            *self = Self::default();
            return true;
        }
        // Only real progress (a status change, or a todo added or finished)
        // earns fresh attempts. Rewording, details, or lane moves do not, so
        // a turn of pure todo edits cannot keep the poke cycle alive forever.
        let fingerprint: Vec<(String, String)> = incomplete
            .into_iter()
            .map(|todo| (todo.content.clone(), todo.status.clone()))
            .collect();
        if self.fingerprint.as_ref() != Some(&fingerprint) {
            self.fingerprint = Some(fingerprint);
            self.attempts = 0;
        }
        if self.attempts >= INCOMPLETE_TODO_MAX_ATTEMPTS {
            return false;
        }
        self.attempts += 1;
        true
    }
}

/// Everything the policy reads about a session's todo state at turn end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TodoSnapshot {
    #[serde(default)]
    pub todos: Vec<TodoItem>,
    #[serde(default)]
    pub plan: TodoPlan,
    #[serde(default)]
    pub goals: Vec<TodoGoal>,
    /// Deferred quality-check points recorded by todo writes this turn.
    #[serde(default)]
    pub gate_observations: Vec<GateObservation>,
    /// The private one-shot long-session review is due and not yet delivered.
    #[serde(default)]
    pub long_session_review_due: bool,
    /// Session-scoped background tasks confirmed to still be running. Missing
    /// or terminal task IDs must not suppress actionable work.
    #[serde(default)]
    pub running_background_tasks: Vec<String>,
    /// Assigned worker sessions confirmed to have a live turn, never the root itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_workers: Vec<String>,
    /// The daemon dispatches this coordinator's explicitly worker-owned lanes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub defer_worker_lanes: bool,
}

/// Persistent side effects a decision requires. Apply them whether or not a
/// follow-up was produced: an empty digest still consumes the observation log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoEffects {
    #[serde(default)]
    pub clear_gate_observations: bool,
    #[serde(default)]
    pub mark_long_session_review_delivered: bool,
}

impl TodoEffects {
    pub fn is_empty(&self) -> bool {
        !self.clear_gate_observations && !self.mark_long_session_review_delivered
    }
}

/// Completion-confidence summary over the completed todos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfidenceSummary {
    /// Priority-weighted average of recorded completion confidence.
    pub average: Option<ConfidenceState>,
    pub needs_validation: bool,
    pub spike_detected: bool,
}

fn priority_weight(priority: &str) -> u32 {
    match priority {
        "high" => 3,
        "medium" => 2,
        _ => 1,
    }
}

impl ConfidenceSummary {
    pub fn of(todos: &[TodoItem]) -> Self {
        let completed: Vec<&TodoItem> = todos
            .iter()
            .filter(|todo| todo_status_is_completed(&todo.status))
            .collect();
        let (mut sum, mut weight) = (0u32, 0u32);
        for todo in &completed {
            if let Some(state) = todo.completion_confidence {
                let w = priority_weight(&todo.priority);
                sum += u32::from(state.level()) * w;
                weight += w;
            }
        }
        let average =
            (weight > 0).then(|| ConfidenceState::from_level(((sum + weight / 2) / weight) as u8));
        let needs_validation = !completed.is_empty()
            && completed.iter().any(|todo| {
                todo.completion_confidence.is_none()
                    || !completion_confidence_passes(todo.completion_confidence)
            });
        Self {
            average,
            needs_validation,
            spike_detected: !spike_completed_todos(todos).is_empty(),
        }
    }

    pub fn label(&self) -> String {
        self.average
            .map(|state| state.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }
}
