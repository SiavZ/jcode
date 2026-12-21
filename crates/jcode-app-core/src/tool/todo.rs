#![cfg_attr(test, allow(clippy::await_holding_lock))]
use super::{Tool, ToolContext, ToolOutput};
use crate::bus::{Bus, BusEvent, TodoEvent};
#[cfg(test)]
use crate::todo::save_todos;
use crate::todo::{
    GateObservation, GateObservationKind, SEVERE_INTENT_MISUNDERSTANDING,
    TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE, TodoGoal, TodoGoalChange, TodoGoalField,
    TodoItem, TodoPlan, TodoPlanChange, TodoPlanField, append_gate_observations,
    feedback_loop_passes, intent_understanding_passes, load_goals, load_plan, load_todos,
    save_goals, save_plan, update_todo_review_cycle,
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub struct TodoTool;

#[path = "todo_names.rs"]
mod names;

#[path = "todo_future.rs"]
mod future;

#[cfg(test)]
#[path = "todo_name_tests.rs"]
mod name_tests;

#[cfg(test)]
#[path = "todo_pause_tests.rs"]
mod pause_tests;

#[cfg(test)]
#[path = "todo_lane_dependency_tests.rs"]
mod lane_dependency_tests;

mod input;
use input::*;
mod patch;
use patch::*;
mod assessment;
use assessment::*;
mod schema;

/// Validate the entire replacement before touching either todo storage or
/// background delivery. A terminal dependency remains valid but needs no wake.
async fn prepare_background_dependencies(
    manager: &crate::background::BackgroundTaskManager,
    session_id: &str,
    previous: &[TodoItem],
    todos: &[TodoItem],
) -> Result<()> {
    let mut ids: HashMap<&str, (bool, bool)> = HashMap::new();
    for todo in todos {
        let prior = previous.iter().find(|old| old.id == todo.id);
        let active = !crate::todo::todo_status_is_completed(&todo.status)
            && !crate::todo::todo_status_is_cancelled(&todo.status)
            && !crate::todo::todo_requires_user_auth(todo);
        for id in &todo.waiting_on {
            // Check before the manager constructs any filesystem path.
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            {
                bail!("Invalid waiting_on background task ID: {id}");
            }
            let is_new = !prior.is_some_and(|old| old.waiting_on.contains(id));
            let entry = ids.entry(id).or_default();
            entry.0 |= is_new;
            entry.1 |= active;
        }
    }
    let mut running = Vec::new();
    let mut awaits = Vec::new();
    for (id, (is_new, active)) in ids {
        if id.starts_with(crate::todo::await_dependency::ID_PREFIX) {
            let dependency =
                crate::todo::await_dependency::load(&crate::storage::runtime_dir(), id);
            match dependency {
                Some(dependency) => {
                    if dependency.session_id != session_id {
                        bail!("waiting_on await does not belong to this session: {id}");
                    }
                    if active && dependency.is_running() {
                        awaits.push(id);
                    }
                }
                None if is_new => bail!("Unknown waiting_on await dependency: {id}"),
                None => {}
            }
            continue;
        }
        let Some(task) = manager.dependency_status(session_id, id).await else {
            if is_new {
                bail!("Unknown waiting_on background task: {id}");
            }
            // Cleanup can remove historical task files. Retaining that same
            // todo's reference must not prevent unrelated or assessment writes.
            continue;
        };
        if task.task_id != id {
            bail!("Unknown waiting_on background task: {id}");
        }
        if task.session_id != session_id {
            bail!("waiting_on background task does not belong to this session: {id}");
        }
        if active && task.status == crate::bus::BackgroundTaskStatus::Running {
            running.push(id);
        }
    }
    for id in awaits {
        crate::server::subscribe_await_dependency(id, session_id)?;
    }
    for id in running {
        // The task may finish between validation and subscription. Terminal
        // dependencies do not block, and callers re-read current task state.
        manager.update_delivery(id, true, true).await?;
    }
    Ok(())
}

impl TodoTool {
    pub fn new() -> Self {
        Self
    }
}

/// How a todo call wrote, for measuring whether agents use incremental edits
/// instead of resending the list. Counted locally in
/// `~/.jcode/stats/todo-write-modes.json`; nothing leaves the machine.
fn todo_write_mode(input: &Value) -> &'static str {
    let has = |key: &str| input.get(key).is_some_and(|value| !value.is_null());
    match (
        has("todos") || has("phases"),
        has("update") || has("add") || has("remove") || has("cancel"),
    ) {
        (true, _) => "full",
        (false, true) => "patch",
        (false, false) if has("goals") || has("plan") || has("future_work") => "assessment",
        _ => "read",
    }
}

fn record_todo_write_mode(input: &Value) {
    static COUNTER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = COUNTER_LOCK.lock() else {
        return;
    };
    let mode = todo_write_mode(input);
    let Ok(dir) = crate::storage::jcode_dir().map(|dir| dir.join("stats")) else {
        return;
    };
    let path = dir.join("todo-write-modes.json");
    let mut counts: HashMap<String, u64> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    *counts.entry(mode.to_string()).or_default() += 1;
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::logging::warn(&format!(
            "Failed to create todo statistics directory {}: {error}",
            dir.display()
        ));
        return;
    }
    if let Err(error) = crate::storage::write_json_fast(&path, &counts) {
        crate::logging::warn(&format!(
            "Failed to persist todo write statistics {}: {error}",
            path.display()
        ));
    }
}

/// Normalize a goal's group label: trimmed, with empty/whitespace collapsed
/// to `None` (the implicit goal of an ungrouped list).
#[path = "todo_telemetry.rs"]
mod todo_telemetry;
use todo_telemetry::*;

#[path = "todo_goals.rs"]
mod todo_goals;
use todo_goals::{
    clear_resumed_goal_cannot_complete, ignored_goal_groups_note, merge_goals, prune_orphaned_goals,
};

fn build_todo_output(
    todos: Vec<TodoItem>,
    plan: TodoPlan,
    goals: Vec<TodoGoal>,
    plan_change: Option<TodoPlanChange>,
    goal_changes: Option<Vec<TodoGoalChange>>,
    continuations: impl IntoIterator<Item = String>,
) -> Result<ToolOutput> {
    let remaining = todos
        .iter()
        .filter(|todo| todo.status != "completed")
        .count();
    let mut text = serde_json::to_string_pretty(&names::public_todos(&todos)?)?;
    if plan != TodoPlan::default() {
        text.push_str("\n\nPlan:\n");
        text.push_str(&serde_json::to_string_pretty(&plan)?);
    }
    if !goals.is_empty() {
        text.push_str("\n\nGoals:\n");
        text.push_str(&serde_json::to_string_pretty(&goals)?);
    }
    if let Some(plan_change) = plan_change.as_ref() {
        text.push_str("\n\nPlan updates:\n");
        text.push_str(&serde_json::to_string_pretty(plan_change)?);
    }
    if let Some(goal_changes) = goal_changes.as_ref().filter(|changes| !changes.is_empty()) {
        text.push_str("\n\nGoal updates:\n");
        text.push_str(&serde_json::to_string_pretty(goal_changes)?);
    }
    for continuation in continuations {
        text.push_str("\n\n");
        text.push_str(&continuation);
    }
    let mut metadata = json!({"todos": todos, "plan": plan, "goals": goals});
    if let Some(plan_change) = plan_change {
        metadata["plan_update"] = serde_json::to_value(plan_change)?;
    }
    if let Some(goal_changes) = goal_changes.filter(|changes| !changes.is_empty()) {
        metadata["goal_updates"] = serde_json::to_value(goal_changes)?;
    }
    Ok(ToolOutput::new(text)
        .with_title(format!("{} todos", remaining))
        .with_metadata(metadata))
}

#[path = "todo_normalize.rs"]
mod normalize;
use normalize::normalize_todo_input;

#[async_trait]
impl Tool for TodoTool {
    fn name(&self) -> &str {
        "todo"
    }

    fn description(&self) -> &str {
        // SECURITY/EVAL: This is model-visible calibration text. Keep it
        // deliberately handwritten. Never generate it from gate constants or
        // interpolate private thresholds, because that would teach the model
        // how to target the evaluator instead of reporting an honest assessment.
        "Track this session's work as a phased todo plan with goal assessments; \
         use it very frequently and keep status current."
    }

    fn parameters_schema(&self) -> Value {
        schema::parameters_schema()
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        for _ in 0..16 {
            if let Some(output) = self.try_edit(&input, &ctx).await? {
                return Ok(output);
            }
        }
        bail!("Todo plan kept changing during this edit. Retry against the latest plan.")
    }
}

impl TodoTool {
    async fn try_edit(
        &self,
        write_mode_input: &Value,
        ctx: &ToolContext,
    ) -> Result<Option<ToolOutput>> {
        let previous = load_todos(&ctx.session_id)?;
        let mut cancellations = Vec::new();
        let input = prepare_todo_patch(
            write_mode_input.clone(),
            || serde_json::to_value(&previous).unwrap_or(Value::Array(Vec::new())),
            &mut cancellations,
        )?;
        let params = parse_todo_input(input)?;
        let is_write = params.future_work.is_some()
            || params.todos.is_some()
            || params.goals.is_some()
            || params.plan.is_some();
        let operation = if is_write { "write" } else { "read" };
        let result = if is_write {
            // Goals/plan-only writes keep the stored todo list.
            let mut todos = params.todos.unwrap_or_else(|| previous.clone());
            if let Some(todo) = todos.iter().find(|todo| {
                crate::todo::todo_status_is_cancelled(&todo.status)
                    && !previous.iter().any(|old| {
                        old.id == todo.id && crate::todo::todo_status_is_cancelled(&old.status)
                    })
            }) {
                bail!(
                    "use cancel with a name and reason to withdraw {:?}, not a cancelled status",
                    todo.content
                );
            }
            let stored_plan = load_plan(&ctx.session_id)?;
            let mut plan = merge_plan(&stored_plan, params.plan);
            let stored_goals = load_goals(&ctx.session_id)?;
            let incoming_goals = params.goals;
            let merged_goals = merge_goals(&stored_goals, incoming_goals.clone());
            let direction_note = future::review(
                &previous,
                &mut todos,
                &mut plan,
                &merged_goals,
                params.future_work,
            )?;
            crate::todo::stages::normalize_lane_owners(&mut todos);
            crate::todo::store::validate_session_lane_dependencies(
                &crate::storage::jcode_dir()?,
                &ctx.session_id,
                &todos,
            )
            .map_err(anyhow::Error::msg)?;
            for todo in &mut todos {
                // Finished work needs no authorization, and a reason only
                // describes the dependencies it was written for.
                if !crate::todo::is_incomplete_todo(todo) {
                    todo.requires_user_auth = None;
                }
                if todo.waiting_on.is_empty() {
                    todo.waiting_reason = None;
                }
            }
            prepare_background_dependencies(
                crate::background::global(),
                &ctx.session_id,
                &previous,
                &todos,
            )
            .await?;
            // Dependency subscriptions may yield. Retry the original named
            // edits, not a stale full list, before recording any side effects.
            let write = crate::todo::TodoWrite::lock(&ctx.session_id)?;
            if write.load()? != previous
                || load_goals(&ctx.session_id)? != stored_goals
                || load_plan(&ctx.session_id)? != stored_plan
            {
                return Ok(None);
            }
            record_todo_write_mode(write_mode_input);
            merge_confidence_history(&previous, &mut todos);
            (|| {
                let ignored_goals =
                    ignored_goal_groups_note(incoming_goals.as_deref().unwrap_or_default(), &todos);
                let mut goals = prune_orphaned_goals(merged_goals, &todos);
                clear_resumed_goal_cannot_complete(
                    &mut goals,
                    incoming_goals.as_deref(),
                    &previous,
                    &todos,
                );
                let (observations, mut nudges) =
                    record_reframe_observations(&plan, &goals, &todos, &previous);
                nudges.extend(ignored_goals);
                nudges.extend(direction_note);
                nudges.extend(crate::todo::throughput::imbalance_nudge_on_write(
                    &previous, &todos,
                ));
                for observation in &observations {
                    let kind = match observation.kind {
                        GateObservationKind::IntentUnderstanding => {
                            crate::telemetry::TodoGateKind::IntentUnderstanding
                        }
                        GateObservationKind::ClosedFeedbackLoop => {
                            crate::telemetry::TodoGateKind::ClosedFeedbackLoop
                        }
                        GateObservationKind::FeedbackLoopRelevance => {
                            crate::telemetry::TodoGateKind::FeedbackLoopRelevance
                        }
                        GateObservationKind::FeedbackLoopCoverage => {
                            crate::telemetry::TodoGateKind::FeedbackLoopCoverage
                        }
                        GateObservationKind::FeedbackLoopTraceability => {
                            crate::telemetry::TodoGateKind::FeedbackLoopTraceability
                        }
                    };
                    crate::telemetry::record_todo_gate(kind);
                }
                // Best-effort: a failure to persist the observation log must not
                // fail the todo write itself. The cost is a missing reminder.
                if let Err(err) = append_gate_observations(&ctx.session_id, &observations) {
                    crate::logging::warn(&format!(
                        "[tool:todo] failed to record gate observations session_id={} error={}",
                        ctx.session_id, err
                    ));
                }
                // Assessment-only writes, especially quality-gate retries,
                // should render the fields that changed instead of repeating an
                // otherwise identical todo plan.
                let assessment_only = todos == previous;
                let concise_goal_changes = (assessment_only && !stored_goals.is_empty())
                    .then(|| goal_changes(&stored_goals, &goals));
                let concise_plan_change = assessment_only
                    .then(|| plan_change(&stored_plan, &plan))
                    .flatten();
                if !cancellations.is_empty() {
                    crate::todo::store::append_cancellations(
                        &crate::storage::jcode_dir()?,
                        &ctx.session_id,
                        &cancellations,
                    )?;
                }
                write.save(&todos)?;
                save_goals(&ctx.session_id, &goals)?;
                save_plan(&ctx.session_id, &plan)?;
                if let Err(err) = update_todo_review_cycle(&ctx.session_id, &previous, &todos) {
                    crate::logging::warn(&format!(
                        "[tool:todo] failed to update review cycle session_id={} error={}",
                        ctx.session_id, err
                    ));
                }
                record_todo_telemetry(&previous, &todos, &goals, &plan);

                Bus::global().publish(BusEvent::TodoUpdated(TodoEvent {
                    session_id: ctx.session_id.clone(),
                    todos: todos.clone(),
                }));
                drop(write);

                build_todo_output(
                    todos,
                    plan,
                    goals,
                    concise_plan_change,
                    concise_goal_changes,
                    nudges,
                )
            })()
        } else {
            record_todo_write_mode(write_mode_input);
            let goals = load_goals(&ctx.session_id).unwrap_or_default();
            let plan = load_plan(&ctx.session_id).unwrap_or_default();
            record_todo_telemetry(&previous, &previous, &goals, &plan);
            build_todo_output(previous, plan, goals, None, None, Vec::new())
        };
        result.map(Some).map_err(|err| {
            crate::logging::warn(&format!(
                "[tool:todo] operation failed operation={} session_id={} error={}",
                operation, ctx.session_id, err
            ));
            err
        })
    }
}

#[cfg(test)]
#[path = "todo_tests.rs"]
mod tests;
