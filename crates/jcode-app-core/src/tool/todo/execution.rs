// Purpose: Apply edits against a checked snapshot, reconcile plans and goals and publish saved todo updates.
// Invariants: Recheck state under the write lock after awaiting dependencies, retry at most sixteen times and propagate persistence failures.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-app-core/src/tool/todo/schema.rs
// ├── crates/jcode-app-core/src/tool/todo_future.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// ├── crates/jcode-todo-policy/src/throughput.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// └── external: serde_json [runtime]
use super::*;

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
