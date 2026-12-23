// Purpose: Normalize status and group names and evaluate completion, confidence, feedback and blocking conditions.
// Invariants: Scale feedback requirements by difficulty and only pause unfinished items for a nonblank auth request.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/quality.rs
// └── crates/jcode-task-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_normalize.rs
// ├── crates/jcode-app-core/src/tool/todo_pause_tests.rs
// ├── crates/jcode-todo-policy/src/completion_report.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/messages/tests.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/stages/native.rs
// ├── crates/jcode-todo-policy/src/tests.rs
// ├── crates/jcode-todo-policy/src/tests/digest.rs
// ├── crates/jcode-todo-policy/src/throughput.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// └── crates/jcode-tui/src/tui/app/todos_view/markdown.rs
use jcode_task_types::{
    Autonomy, ConfidenceState, DeliveryState, Difficulty, FeedbackLoopCoverage,
    FeedbackLoopRelevance, FeedbackLoopState, FeedbackLoopTraceability, IntentUnderstanding,
    IterationMaturity, TodoGoal, TodoItem,
};

/// Return the canonical todo status for model-written status vocabulary.
///
/// The todo tool historically accepted any string, so persisted sessions can
/// contain natural completion synonyms such as `done` or `finished`. Keep this
/// helper tolerant for those sessions even though new tool calls advertise a
/// constrained vocabulary.
pub fn canonical_todo_status(status: &str) -> Option<&'static str> {
    let status = status.trim();
    if status.eq_ignore_ascii_case("pending") {
        Some("pending")
    } else if status.eq_ignore_ascii_case("in_progress")
        || status.eq_ignore_ascii_case("in progress")
        || status.eq_ignore_ascii_case("in-progress")
    {
        Some("in_progress")
    } else if status.eq_ignore_ascii_case("completed")
        || status.eq_ignore_ascii_case("complete")
        || status.eq_ignore_ascii_case("done")
        || status.eq_ignore_ascii_case("finished")
    {
        Some("completed")
    } else if status.eq_ignore_ascii_case("cancelled") || status.eq_ignore_ascii_case("canceled") {
        Some("cancelled")
    } else {
        None
    }
}

pub fn todo_status_is_completed(status: &str) -> bool {
    canonical_todo_status(status) == Some("completed")
}

pub fn todo_status_is_cancelled(status: &str) -> bool {
    canonical_todo_status(status) == Some("cancelled")
}

/// Whether the plan's intent understanding is solid enough to work against.
pub fn intent_understanding_passes(state: Option<IntentUnderstanding>) -> bool {
    state.is_some_and(|state| state >= IntentUnderstanding::Clear)
}

/// Whether a goal's feedback loop reports back on the requirements by itself.
pub fn feedback_loop_passes(state: Option<FeedbackLoopState>) -> bool {
    state.is_some_and(|state| state >= FeedbackLoopState::Closed)
}

/// Minimum directness expected from a completion check. More involved goals
/// need checks aligned with acceptance behavior rather than a representative
/// proxy alone.
pub fn required_feedback_loop_relevance(difficulty: Option<Difficulty>) -> FeedbackLoopRelevance {
    if difficulty.is_some_and(|difficulty| difficulty >= Difficulty::Involved) {
        FeedbackLoopRelevance::AcceptanceAligned
    } else {
        FeedbackLoopRelevance::Representative
    }
}

/// Minimum breadth expected from a completion check. More involved goals must
/// include edge cases and integration boundaries as well as their main paths.
pub fn required_feedback_loop_coverage(difficulty: Option<Difficulty>) -> FeedbackLoopCoverage {
    if difficulty.is_some_and(|difficulty| difficulty >= Difficulty::Involved) {
        FeedbackLoopCoverage::EdgeAndIntegrationPaths
    } else {
        FeedbackLoopCoverage::MainPaths
    }
}

pub fn feedback_loop_relevance_passes(goal: &TodoGoal) -> bool {
    goal.feedback_loop_relevance
        .is_some_and(|state| state >= required_feedback_loop_relevance(goal.difficulty))
}

pub fn feedback_loop_coverage_passes(goal: &TodoGoal) -> bool {
    goal.feedback_loop_coverage
        .is_some_and(|state| state >= required_feedback_loop_coverage(goal.difficulty))
}

pub fn required_feedback_loop_traceability(
    difficulty: Option<Difficulty>,
) -> FeedbackLoopTraceability {
    if difficulty.is_some_and(|difficulty| difficulty >= Difficulty::Involved) {
        FeedbackLoopTraceability::Complete
    } else {
        FeedbackLoopTraceability::Partial
    }
}

pub fn feedback_loop_traceability_passes(goal: &TodoGoal) -> bool {
    goal.feedback_loop_traceability
        .is_some_and(|state| state >= required_feedback_loop_traceability(goal.difficulty))
}

/// Whether a completed todo carries enough evidence behind its completion.
pub fn completion_confidence_passes(state: Option<ConfidenceState>) -> bool {
    state.is_some_and(|state| state >= ConfidenceState::Validated)
}

/// Only delivery of the requested outcome clears the delivery gap, regardless
/// of difficulty or verification.
pub fn required_delivery_state(_difficulty: Option<Difficulty>) -> DeliveryState {
    DeliveryState::Delivered
}

/// Whether a completed goal's delivery and validation clear their
/// difficulty-calibrated bars.
pub fn delivery_state_passes(goal: &TodoGoal) -> bool {
    let delivery_passes = goal
        .delivery_state
        .is_some_and(|state| state >= required_delivery_state(goal.difficulty));
    let autonomy_passes = goal
        .autonomy
        .is_some_and(|state| state >= Autonomy::NecessaryFollowthrough);
    let iteration_passes = goal
        .iteration_maturity
        .is_some_and(IterationMaturity::permits_completion);
    let stopping_evidence_passes = !matches!(
        goal.iteration_maturity,
        Some(
            IterationMaturity::PlateauConfirmed
                | IterationMaturity::ConstraintsExhausted
                | IterationMaturity::BudgetExhausted
        )
    ) || goal
        .stopping_evidence
        .as_deref()
        .is_some_and(|evidence| !evidence.trim().is_empty());
    delivery_passes
        && autonomy_passes
        && iteration_passes
        && stopping_evidence_passes
        && feedback_loop_relevance_passes(goal)
        && feedback_loop_coverage_passes(goal)
        && feedback_loop_traceability_passes(goal)
}

/// A completed todo is considered spike-finished when its final recorded
/// confidence step jumps from speculative straight to verified. Ordinary gains
/// after validation (including plausible to verified) do not merit another turn.
pub const TODO_CONFIDENCE_SPIKE_LEVELS: u8 = 3;

/// A first plan write that admits to not knowing what it is being asked to do
/// gets one immediate nudge, because a whole turn spent on the wrong task
/// cannot be recovered at turn end. Every other write-time check is deferred
/// to the turn-end digest.
pub const SEVERE_INTENT_MISUNDERSTANDING: IntentUnderstanding = IntentUnderstanding::Uncertain;

pub(crate) fn normalized_group(group: Option<&str>) -> Option<String> {
    group
        .map(str::trim)
        .filter(|group| !group.is_empty())
        .map(str::to_string)
}

/// Completed todos whose final recorded confidence step jumped the entire
/// scale. Planning confidence and completion confidence describe different
/// things, so records without an observed history cannot establish a spike.
pub fn spike_completed_todos(todos: &[TodoItem]) -> Vec<&TodoItem> {
    fn is_spike(from: ConfidenceState, to: ConfidenceState) -> bool {
        to.level().saturating_sub(from.level()) >= TODO_CONFIDENCE_SPIKE_LEVELS
    }
    todos
        .iter()
        .filter(|todo| todo_status_is_completed(&todo.status))
        .filter(|todo| match todo.confidence_history.as_slice() {
            [] | [_] => false,
            history => {
                let last = history[history.len() - 1];
                todo.completion_confidence == Some(last)
                    && is_spike(history[history.len() - 2], last)
            }
        })
        .collect()
}

pub fn is_incomplete_todo(todo: &TodoItem) -> bool {
    !todo_status_is_completed(&todo.status) && !todo_status_is_cancelled(&todo.status)
}

/// A dependency blocks a todo only while the referenced task is running.
/// Keeping the runtime lookup outside this pure helper lets every client use
/// the same rule without guessing from the todo's status or model prose.
pub fn todo_waits_on_running_task(
    todo: &TodoItem,
    mut is_running: impl FnMut(&str) -> bool,
) -> bool {
    todo.waiting_on.iter().any(|task_id| is_running(task_id))
}

/// The declared reason a goal is impossible to complete, if any.
pub fn goal_cannot_complete(goal: &TodoGoal) -> Option<&str> {
    goal.cannot_complete
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
}

/// Items carry no block of their own. Unfinished work stops being continued
/// only when its whole goal was declared impossible to complete.
pub fn todo_goal_cannot_complete(todo: &TodoItem, goals: &[TodoGoal]) -> bool {
    is_incomplete_todo(todo) && todo_cannot_complete_reason(todo, goals).is_some()
}

pub fn todo_cannot_complete_reason<'a>(todo: &TodoItem, goals: &'a [TodoGoal]) -> Option<&'a str> {
    let group = normalized_group(todo.group.as_deref());
    goals
        .iter()
        .find(|goal| normalized_group(goal.group.as_deref()) == group)
        .and_then(goal_cannot_complete)
}

/// Only a valid authorization request on unfinished work pauses it.
/// Programmatically constructed snapshots may bypass field validation.
pub fn todo_requires_user_auth(todo: &TodoItem) -> bool {
    is_incomplete_todo(todo)
        && todo
            .requires_user_auth
            .as_ref()
            .is_some_and(|required| !required.reason.trim().is_empty())
}
