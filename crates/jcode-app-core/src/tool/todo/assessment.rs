// Purpose: Diff plan and goal fields, merge plan intent with stored history, and record deferred gate observations for low intent and feedback loop scores.
// Invariants: Score histories are tool-maintained, and only a severely low first intent assessment returns an immediate continuation while other weak scores are deferred to the turn-end digest.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// └── crates/jcode-base/src/todo.rs
use super::*;

pub(super) fn changed_goal_fields(
    before: Option<&TodoGoal>,
    after: Option<&TodoGoal>,
) -> Vec<TodoGoalField> {
    let mut fields = Vec::new();
    if before.and_then(|goal| goal.closed_feedback_loop)
        != after.and_then(|goal| goal.closed_feedback_loop)
    {
        fields.push(TodoGoalField::ClosedFeedbackLoop);
    }
    if before.and_then(|goal| goal.feedback_loop.as_ref())
        != after.and_then(|goal| goal.feedback_loop.as_ref())
    {
        fields.push(TodoGoalField::FeedbackLoop);
    }
    if before.and_then(|goal| goal.feedback_loop_relevance)
        != after.and_then(|goal| goal.feedback_loop_relevance)
    {
        fields.push(TodoGoalField::FeedbackLoopRelevance);
    }
    if before.and_then(|goal| goal.feedback_loop_coverage)
        != after.and_then(|goal| goal.feedback_loop_coverage)
    {
        fields.push(TodoGoalField::FeedbackLoopCoverage);
    }
    if before.and_then(|goal| goal.feedback_loop_traceability)
        != after.and_then(|goal| goal.feedback_loop_traceability)
    {
        fields.push(TodoGoalField::FeedbackLoopTraceability);
    }
    if before.and_then(|goal| goal.delivery_state) != after.and_then(|goal| goal.delivery_state) {
        fields.push(TodoGoalField::DeliveryState);
    }
    if before.and_then(|goal| goal.verification_state)
        != after.and_then(|goal| goal.verification_state)
    {
        fields.push(TodoGoalField::VerificationState);
    }
    if before.and_then(|goal| goal.autonomy) != after.and_then(|goal| goal.autonomy) {
        fields.push(TodoGoalField::Autonomy);
    }
    if before.and_then(|goal| goal.iteration_maturity)
        != after.and_then(|goal| goal.iteration_maturity)
    {
        fields.push(TodoGoalField::IterationMaturity);
    }
    if before.and_then(|goal| goal.stopping_evidence.as_ref())
        != after.and_then(|goal| goal.stopping_evidence.as_ref())
    {
        fields.push(TodoGoalField::StoppingEvidence);
    }
    if before.and_then(|goal| goal.cannot_complete.as_ref())
        != after.and_then(|goal| goal.cannot_complete.as_ref())
    {
        fields.push(TodoGoalField::CannotComplete);
    }
    fields
}

/// Merge the incoming plan-level intent assessment with the stored one.
///
/// User intention describes why the user asked for the work and should remain
/// stable while the agent revises its steps or scores, so an omitted intention
/// inherits the stored value. Sending an empty string clears it. The intent
/// score's history is tool-maintained, so a model-supplied trail is discarded.
pub(super) fn merge_plan(stored: &TodoPlan, incoming: Option<TodoPlan>) -> TodoPlan {
    let Some(mut plan) = incoming else {
        return stored.clone();
    };
    if plan.title.is_none() {
        plan.title = stored.title.clone();
    }
    if plan.user_intention.is_none() {
        plan.user_intention = stored.user_intention.clone();
    }
    if plan.understands_user_intent.is_none() {
        plan.understands_user_intent = stored.understands_user_intent;
    }
    plan.future_work = stored.future_work.clone();
    plan.understands_user_intent_history = stored.understands_user_intent_history.clone();
    record_score_observation(
        &mut plan.understands_user_intent_history,
        plan.understands_user_intent,
    );
    plan
}

pub(super) fn plan_change(before: &TodoPlan, after: &TodoPlan) -> Option<TodoPlanChange> {
    let mut fields = Vec::new();
    if before.title != after.title {
        fields.push(TodoPlanField::Title);
    }
    if before.user_intention != after.user_intention {
        fields.push(TodoPlanField::UserIntention);
    }
    if before.understands_user_intent != after.understands_user_intent {
        fields.push(TodoPlanField::UnderstandsUserIntent);
    }
    (!fields.is_empty()).then(|| TodoPlanChange {
        before: Some(before.clone()),
        after: Some(after.clone()),
        fields,
    })
}

pub(super) fn goal_changes(before: &[TodoGoal], after: &[TodoGoal]) -> Vec<TodoGoalChange> {
    let mut changes = Vec::new();
    for current in after {
        let key = goal_group_key(current.group.as_deref());
        let previous = before
            .iter()
            .find(|goal| goal_group_key(goal.group.as_deref()) == key);
        let fields = changed_goal_fields(previous, Some(current));
        if !fields.is_empty() {
            changes.push(TodoGoalChange {
                before: previous.cloned(),
                after: Some(current.clone()),
                fields,
            });
        }
    }
    for previous in before {
        let key = goal_group_key(previous.group.as_deref());
        if after
            .iter()
            .any(|goal| goal_group_key(goal.group.as_deref()) == key)
        {
            continue;
        }
        let fields = changed_goal_fields(Some(previous), None);
        if !fields.is_empty() {
            changes.push(TodoGoalChange {
                before: Some(previous.clone()),
                after: None,
                fields,
            });
        }
    }
    changes
}

/// Record the points this write would previously have interrupted on, and
/// return the rare continuation that is still worth sending immediately.
///
/// Previously both checks emitted a continuation on every applicable write for
/// as long as the score stayed low. That punished the common healthy case:
/// understanding of a request starts low and rises as the agent explores, so an
/// agent already resolving the ambiguity was repeatedly told to stop and go
/// resolve the ambiguity. On long iterative turns the same text reattached to
/// every todo call, spending reasoning on re-justifying the plan instead of on
/// the work.
///
/// So the checks are deferred: observations accumulate and are replayed once at
/// turn end by `build_gate_digest`. Deferred, not forgiven. A score that climbs
/// late is still raised, because the work done while it was low was never
/// governed by the better loop that arrived afterwards. The one exception is a
/// first plan write that scores severely low, where the agent is admitting it
/// does not know the task at all and a whole turn of wrong work cannot be undone
/// at turn end.
pub(super) fn record_reframe_observations(
    plan: &TodoPlan,
    goals: &[TodoGoal],
    todos: &[TodoItem],
    previous: &[TodoItem],
) -> (Vec<GateObservation>, Vec<String>) {
    let mut observations = Vec::new();
    let mut immediate = Vec::new();
    let any_open = todos
        .iter()
        .any(|todo| todo.status != "completed" && todo.status != "cancelled");
    if any_open && !intent_understanding_passes(plan.understands_user_intent) {
        observations.push(GateObservation {
            kind: GateObservationKind::IntentUnderstanding,
            group: None,
            state: plan
                .understands_user_intent
                .map(|state| state.as_str().to_string()),
        });
        // Only on the first observation of the plan, so a persistently low
        // assessment is reported once at turn end rather than on every write.
        let first_assessment = plan.understands_user_intent_history.len() <= 1;
        if first_assessment
            && plan
                .understands_user_intent
                .is_some_and(|state| state <= SEVERE_INTENT_MISUNDERSTANDING)
        {
            immediate.push(TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE.to_string());
        }
    }
    let closed_now = crate::todo::groups_closed_by_update(previous, todos);
    for goal in goals {
        let group_open = todos.iter().any(|todo| {
            goal_group_key(todo.group.as_deref()) == goal.group
                && todo.status != "completed"
                && todo.status != "cancelled"
        });
        // A group this write closes counts too: a goal created and finished in
        // one step is otherwise never observed, and one-step completions are
        // where a weak feedback loop hides best.
        if !group_open && !closed_now.contains(&goal.group) {
            continue;
        }
        if !feedback_loop_passes(goal.closed_feedback_loop) {
            observations.push(GateObservation {
                kind: GateObservationKind::ClosedFeedbackLoop,
                group: goal.group.clone(),
                state: goal
                    .closed_feedback_loop
                    .map(|state| state.as_str().to_string()),
            });
        }
        if !crate::todo::feedback_loop_relevance_passes(goal) {
            observations.push(GateObservation {
                kind: GateObservationKind::FeedbackLoopRelevance,
                group: goal.group.clone(),
                state: goal
                    .feedback_loop_relevance
                    .map(|state| state.as_str().to_string()),
            });
        }
        if !crate::todo::feedback_loop_coverage_passes(goal) {
            observations.push(GateObservation {
                kind: GateObservationKind::FeedbackLoopCoverage,
                group: goal.group.clone(),
                state: goal
                    .feedback_loop_coverage
                    .map(|state| state.as_str().to_string()),
            });
        }
        if !crate::todo::feedback_loop_traceability_passes(goal) {
            observations.push(GateObservation {
                kind: GateObservationKind::FeedbackLoopTraceability,
                group: goal.group.clone(),
                state: goal
                    .feedback_loop_traceability
                    .map(|state| state.as_str().to_string()),
            });
        }
    }
    (observations, immediate)
}
