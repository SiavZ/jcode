// Purpose: Expose task records, quality checks, reminders and follow-up policy and derive a session title.
// Invariants: Prefer an explicit plan title, then the active or latest unfinished group before intention and item text.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-todo-policy/src/completion_report.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/directions.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-todo-policy/src/reminder_tests.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/sync_wait.rs
// ├── crates/jcode-todo-policy/src/tests.rs
// └── crates/jcode-todo-policy/src/throughput.rs
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/persistence/tests.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/schema_snapshot.rs
// ├── crates/jcode-harness-api/src/requests.rs
// ├── crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-todo-policy/src/reminder_tests.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
//! Pure todo policy shared by every Jcode client: quality-gate checks, the
//! synthetic continuation messages (auto-poke, gate digest, ownership,
//! completion confidence, final response), and their transcript classifiers.
//!
//! Policy is independent of the agent runtime. Shared disk readers let the SDK
//! and embedding clients use the same dependency state as the TUI.
#![deny(unsafe_code)]

mod digest;
mod messages;
mod ownership;
mod quality;
pub use digest::*;
pub use messages::*;
pub use ownership::*;
pub use quality::*;

pub mod await_dependency;
pub mod completion_report;
pub mod directions;
pub mod followup;
pub mod store;

pub use followup::{
    ConfidenceSummary, Decision, FollowUp, FollowUpKind, FollowUpPolicy,
    INCOMPLETE_TODO_MAX_ATTEMPTS, IncompleteTodoBudget, MAX_GATE_ATTEMPTS, TodoEffects,
    TodoSnapshot,
};

pub use jcode_task_types::{
    Autonomy, ConfidenceState, DeliveryState, Difficulty, FeedbackLoopCoverage,
    FeedbackLoopRelevance, FeedbackLoopState, FeedbackLoopTraceability, FutureDirection,
    IntentRelevance, IntentUnderstanding, IterationMaturity, LANE_OWNER_WORKER, TodoGoal,
    TodoGoalChange, TodoGoalField, TodoItem, TodoPlan, TodoPlanChange, TodoPlanField, TodoUserAuth,
    VerificationState,
};

/// Derive a concise session-title hint from the todo tool's persisted plan.
///
/// Todo groups are intended to name coherent goals, so the group containing the
/// current (or latest incomplete) item is the strongest signal. Ungrouped plans
/// fall back to the plan's user intention, then item text.
pub fn derive_session_title(todos: &[TodoItem], plan: &TodoPlan) -> Option<String> {
    fn non_empty(value: Option<&str>) -> Option<String> {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }

    if let Some(title) = non_empty(plan.title.as_deref()) {
        return Some(title);
    }

    let current = todos
        .iter()
        .rev()
        .find(|todo| todo.status.eq_ignore_ascii_case("in_progress"))
        .or_else(|| {
            todos
                .iter()
                .rev()
                .find(|todo| !todo.status.eq_ignore_ascii_case("completed"))
        })
        .or_else(|| todos.last());

    if let Some(todo) = current {
        if let Some(group) = non_empty(todo.group.as_deref()) {
            return Some(group);
        }

        if let Some(user_intention) = non_empty(plan.user_intention.as_deref()) {
            return Some(user_intention);
        }

        return non_empty(Some(&todo.content));
    }

    non_empty(plan.user_intention.as_deref())
}

#[cfg(test)]
mod reminder_tests;

#[cfg(test)]
mod tests;

pub mod stages;
pub mod sync_wait;
pub mod throughput;
