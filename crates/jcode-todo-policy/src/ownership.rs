// Purpose: Detect newly closed groups, unfinished outcomes and completed items still needing validation.
// Invariants: Respect documented stops and preserve already closed groups when checking new writes. Sort repeated ownership gaps consistently.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// └── crates/jcode-todo-policy/src/quality.rs
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// └── crates/jcode-todo-policy/src/tests.rs
use crate::messages::TODO_OWNERSHIP_CONTINUATION_MESSAGE;
use crate::quality::*;
use jcode_task_types::{DeliveryState, IterationMaturity, TodoGoal, TodoItem};

/// Actionable ownership gaps, rather than the stricter quality assessment in
/// `delivery_state_passes`. Missing metadata is not evidence of unfinished work,
/// and staying within the requested scope is not a failure of ownership. The
/// deferred feedback-loop review already handles validation-quality concerns.
/// Whether the goal records a deliberate stop (confirmed plateau, exhausted
/// constraints or budget) together with the evidence for it.
fn goal_has_documented_stop(goal: &TodoGoal) -> bool {
    let stopped = matches!(
        goal.iteration_maturity,
        Some(
            IterationMaturity::PlateauConfirmed
                | IterationMaturity::ConstraintsExhausted
                | IterationMaturity::BudgetExhausted
        )
    );
    let has_stopping_evidence = goal
        .stopping_evidence
        .as_deref()
        .is_some_and(|evidence| !evidence.trim().is_empty());
    stopped && has_stopping_evidence
}

/// Completed todos that still merit a "validate further" follow-up.
///
/// A todo qualifies when its completion confidence is missing or below the
/// passing bar, unless its group's goal documents why validation stopped. More
/// turns cannot lift an exhausted constraint, so asking again only loops: a
/// session was nudged "Validate further" every few seconds for an item already
/// marked `constraints_exhausted` with stopping evidence.
pub fn todos_needing_validation<'a>(
    todos: &'a [TodoItem],
    goals: &[TodoGoal],
) -> Vec<&'a TodoItem> {
    todos
        .iter()
        .filter(|todo| todo_status_is_completed(&todo.status))
        .filter(|todo| !completion_confidence_passes(todo.completion_confidence))
        .filter(|todo| {
            let group = normalized_group(todo.group.as_deref());
            !goals.iter().any(|goal| {
                normalized_group(goal.group.as_deref()) == group && goal_has_documented_stop(goal)
            })
        })
        .collect()
}

fn ownership_followup_reasons(goal: &TodoGoal) -> Vec<&'static str> {
    // More autonomous work cannot remove an explicitly documented constraint
    // or exhausted budget. Preserve the honest assessment instead of demanding
    // a higher score or repeatedly asking for the unavailable acceptance path.
    if goal_has_documented_stop(goal) || goal_cannot_complete(goal).is_some() {
        return Vec::new();
    }

    let mut reasons = Vec::new();
    if goal
        .delivery_state
        .is_some_and(|state| state < required_delivery_state(goal.difficulty))
    {
        reasons.push("deliver the requested outcome.");
    }
    if goal
        .iteration_maturity
        .is_some_and(|state| !state.permits_completion())
    {
        reasons.push("keep iterating and test the remaining hypotheses.");
    }
    // A documented stop returned above, so a stop reaching here lacks evidence.
    let stopped = matches!(
        goal.iteration_maturity,
        Some(
            IterationMaturity::PlateauConfirmed
                | IterationMaturity::ConstraintsExhausted
                | IterationMaturity::BudgetExhausted
        )
    );
    if stopped {
        reasons.push("gather more evidence about whether the work should stop.");
    }
    reasons
}

/// An explicit undelivered goal is actionable without opting into quality
/// reviews. A goal may precede its first todo or outlive its last attempt.
pub fn undelivered_goal_message(todos: &[TodoItem], goals: &[TodoGoal]) -> Option<String> {
    let mut gaps = Vec::new();
    for goal in goals {
        let Some(state) = goal.delivery_state else {
            continue;
        };
        if state == DeliveryState::Delivered || goal_cannot_complete(goal).is_some() {
            continue;
        }
        let group = normalized_group(goal.group.as_deref());
        let matching = todos
            .iter()
            .filter(|t| normalized_group(t.group.as_deref()) == group);
        // Respect live/paused todos and deliberate cancellation. A mixture
        // of finished and cancelled attempts does not retire a live goal.
        if matching.clone().any(is_incomplete_todo)
            || (matching.clone().next().is_some()
                && matching
                    .into_iter()
                    .all(|t| todo_status_is_cancelled(&t.status)))
        {
            continue;
        }
        gaps.push(format!(
            "\n- Goal \"{}\" ({}): the requested outcome is still undelivered. Add or reopen a concrete next action within the user's request. If the requested outcome is already delivered, record the evidence instead.",
            group.as_deref().unwrap_or("ungrouped goal"),
            state.as_str()
        ));
    }
    gaps.sort_unstable();
    gaps.dedup();
    (!gaps.is_empty()).then(|| format!("{TODO_OWNERSHIP_CONTINUATION_MESSAGE}{}", gaps.concat()))
}

/// Build an ownership continuation that directs work toward each affected goal
/// without exposing fields, scores, thresholds, or pass/fail language.
pub fn build_todo_ownership_continuation_message(todos: &[TodoItem], goals: &[TodoGoal]) -> String {
    let mut groups: Vec<Option<String>> = Vec::new();
    for todo in todos {
        let group = normalized_group(todo.group.as_deref());
        if group_is_complete(todos, &group) && !groups.contains(&group) {
            groups.push(group);
        }
    }

    // The continuation also identifies the outstanding gaps for deduplication.
    // Reordering todos must not make the same issues appear new.
    groups.sort();
    let mut message = String::from(TODO_OWNERSHIP_CONTINUATION_MESSAGE);
    for group in groups {
        let label = group.as_deref().unwrap_or("ungrouped goal");
        let Some(goal) = goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == group)
        else {
            continue;
        };
        for reason in ownership_followup_reasons(goal) {
            message.push_str(&format!("\n- Goal \"{}\": {}", label, reason));
        }
    }
    message
}

fn group_is_complete(todos: &[TodoItem], group: &Option<String>) -> bool {
    let mut matching = todos
        .iter()
        .filter(|todo| normalized_group(todo.group.as_deref()) == *group)
        .peekable();
    matching.peek().is_some() && matching.all(|todo| todo.status == "completed")
}

/// Whether every group newly closed by this update has a sufficient recorded
/// delivery state for its difficulty. Groups completed before this check was
/// introduced are intentionally grandfathered so existing sessions stay writable.
pub fn newly_completed_groups_have_sufficient_delivery(
    previous: &[TodoItem],
    incoming: &[TodoItem],
    goals: &[TodoGoal],
) -> bool {
    let mut groups: Vec<Option<String>> = Vec::new();
    for todo in incoming {
        let group = normalized_group(todo.group.as_deref());
        if !groups.contains(&group) {
            groups.push(group);
        }
    }

    groups.into_iter().all(|group| {
        if !group_is_complete(incoming, &group) || group_is_complete(previous, &group) {
            return true;
        }
        goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == group)
            .is_some_and(delivery_state_passes)
    })
}

/// Whether completed groups have no actionable ownership gaps at turn finish.
/// Unlike the strict delivery assessment, absent metadata and documented stops
/// do not justify an automatic continuation.
pub fn completed_groups_have_sufficient_delivery(todos: &[TodoItem], goals: &[TodoGoal]) -> bool {
    let mut groups: Vec<Option<String>> = Vec::new();
    for todo in todos {
        let group = normalized_group(todo.group.as_deref());
        if !groups.contains(&group) {
            groups.push(group);
        }
    }

    groups.into_iter().all(|group| {
        if !group_is_complete(todos, &group) {
            return true;
        }
        goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == group)
            .is_none_or(|goal| ownership_followup_reasons(goal).is_empty())
    })
}

/// Groups that this update closes: complete in `incoming`, not complete before.
///
/// Quality checks need these as well as the still-open groups. A turn that
/// creates and finishes a group in a single write would otherwise record no
/// observation at all, and the weakest goals are exactly the ones most likely to
/// be declared done in one step.
pub fn groups_closed_by_update(
    previous: &[TodoItem],
    incoming: &[TodoItem],
) -> Vec<Option<String>> {
    let mut groups: Vec<Option<String>> = Vec::new();
    for todo in incoming {
        let group = normalized_group(todo.group.as_deref());
        if groups.contains(&group) {
            continue;
        }
        if group_is_complete(incoming, &group) && !group_is_complete(previous, &group) {
            groups.push(group);
        }
    }
    groups
}
