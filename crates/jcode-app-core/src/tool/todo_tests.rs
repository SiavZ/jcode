// Purpose: Verify assignment transitions, telemetry, goal pruning, plan updates and saved response cards.
// Invariants: Preserve explicit worker assignments, count regrouped tasks once and show only changed assessment fields.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_hierarchy_order_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/hierarchy.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/parsing.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/schema.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn tool_is_named_todo() {
    assert_eq!(TodoTool::new().name(), "todo");
}

#[test]
fn new_in_progress_todo_claims_self_but_other_new_statuses_do_not() {
    for status in ["pending", "in_progress", "completed", "cancelled"] {
        let mut item = todo_in_group(None, "new");
        item.status = status.into();
        let mut incoming = vec![item];

        merge_confidence_history(&[], &mut incoming);

        let expected = (status == "in_progress").then_some("@self");
        assert_eq!(incoming[0].assigned_to.as_deref(), expected, "{status}");
    }
}

#[test]
fn transition_into_in_progress_claims_self() {
    for status in ["pending", "completed", "cancelled"] {
        let mut previous = todo_in_group(None, "existing");
        previous.status = status.into();
        let mut incoming = vec![previous.clone()];
        incoming[0].status = "in_progress".into();

        merge_confidence_history(&[previous], &mut incoming);

        assert_eq!(
            incoming[0].assigned_to.as_deref(),
            Some("@self"),
            "{status}"
        );
    }
}

#[test]
fn rewriting_legacy_unassigned_in_progress_todo_does_not_claim_self() {
    let mut previous = todo_in_group(None, "legacy");
    previous.status = "in_progress".into();
    let mut incoming = vec![previous.clone()];
    incoming[0].content = "updated description".into();
    incoming[0].confidence = Some(crate::todo::ConfidenceState::Validated);

    merge_confidence_history(&[previous], &mut incoming);

    assert_eq!(incoming[0].assigned_to, None);
}

#[test]
fn starting_or_rewriting_todo_preserves_previous_worker_assignment() {
    for status in ["pending", "in_progress", "completed", "cancelled"] {
        let mut previous = todo_in_group(None, "worker-owned");
        previous.status = status.into();
        previous.assigned_to = Some("session_worker".into());
        let mut incoming = vec![todo_in_group(None, "worker-owned")];
        incoming[0].status = "in_progress".into();

        merge_confidence_history(&[previous], &mut incoming);

        assert_eq!(
            incoming[0].assigned_to.as_deref(),
            Some("session_worker"),
            "{status}"
        );
    }
}

#[test]
fn new_in_progress_todo_preserves_explicit_worker_assignment() {
    let mut incoming = vec![todo_in_group(None, "new-worker-owned")];
    incoming[0].status = "in_progress".into();
    incoming[0].assigned_to = Some("session_worker".into());

    merge_confidence_history(&[], &mut incoming);

    assert_eq!(incoming[0].assigned_to.as_deref(), Some("session_worker"));
}

#[path = "todo_tests/hierarchy.rs"]
mod hierarchy;
#[path = "todo_tests/parsing.rs"]
mod parsing;
#[path = "todo_tests/schema.rs"]
mod schema;

fn parse(input: Value) -> Result<TodoInput> {
    parse_todo_input(input)
}

fn goal(group: Option<&str>, state: crate::todo::FeedbackLoopState) -> TodoGoal {
    TodoGoal {
        group: group.map(str::to_string),
        closed_feedback_loop: Some(state),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
        feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
        ..Default::default()
    }
}

/// A plan whose intent assessment clears the private gate, so goal-level
/// tests observe only closed feedback loop behavior.
fn aligned_plan() -> TodoPlan {
    TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("understood".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Clear),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Clear],
    }
}

fn todo_in_group(group: Option<&str>, id: &str) -> TodoItem {
    TodoItem {
        content: format!("task {id}"),
        status: "pending".to_string(),
        priority: "medium".to_string(),
        id: id.to_string(),
        group: group.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn todo_telemetry_derives_lifecycle_groups_and_score_summaries() {
    let mut pending = todo_in_group(Some("build"), "pending");
    pending.confidence = Some(crate::todo::ConfidenceState::Plausible);
    let mut removed = todo_in_group(Some("build"), "removed");
    removed.status = "in_progress".to_string();
    removed.confidence = Some(crate::todo::ConfidenceState::Plausible);
    let previous = vec![pending.clone(), removed];

    pending.status = "completed".to_string();
    pending.completion_confidence = Some(crate::todo::ConfidenceState::Validated);
    let mut created = todo_in_group(Some("verify"), "created");
    created.confidence = Some(crate::todo::ConfidenceState::Plausible);
    let current = vec![pending, created];
    let goals = vec![
        TodoGoal {
            group: Some("build".to_string()),
            closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
            feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
            delivery_state: Some(crate::todo::DeliveryState::Delivered),
            ..Default::default()
        },
        TodoGoal {
            group: Some("verify".to_string()),
            closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::AcceptanceAligned),
            feedback_loop_coverage: Some(
                crate::todo::FeedbackLoopCoverage::EdgeAndIntegrationPaths,
            ),
            delivery_state: Some(crate::todo::DeliveryState::Delivered),
            ..Default::default()
        },
    ];
    let plan = TodoPlan {
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        ..Default::default()
    };

    let update = todo_telemetry_update(&previous, &current, &goals, &plan);
    assert_eq!(update.todos_created, 1);
    assert_eq!(update.todos_completed, 1);
    assert_eq!(update.todos_abandoned, 1);
    assert_eq!(update.current_incomplete, 1);
    assert_eq!(update.list_size, 2);
    assert_eq!(update.groups_completed, 1);
    assert_eq!(update.groups_total, 2);
    assert_eq!(update.confidence.min, Some(80));
    assert_eq!(update.confidence.mean, Some(80.0));
    assert_eq!(update.confidence.count, 2);
    assert_eq!(update.completion_confidence.min, Some(96));
    assert_eq!(update.completion_confidence.count, 1);
    assert_eq!(update.understands_user_intent.min, Some(80));
    assert_eq!(update.closed_feedback_loop.min, Some(88));
    assert_eq!(update.closed_feedback_loop.mean, Some(88.0));
    assert_eq!(update.feedback_loop_relevance.min, Some(75));
    assert_eq!(update.feedback_loop_relevance.count, 2);
    assert_eq!(update.feedback_loop_coverage.min, Some(75));
    assert_eq!(update.feedback_loop_coverage.count, 2);
    assert_eq!(update.end_to_end_ownership.min, Some(98));
    assert_eq!(update.end_to_end_ownership.mean, Some(98.0));
}

#[test]
fn todo_telemetry_regrouping_does_not_create_or_abandon_items() {
    let mut completed = todo_in_group(Some("old"), "a");
    completed.status = "completed".to_string();
    let pending = todo_in_group(Some("old"), "b");
    let previous = vec![completed.clone(), pending.clone()];

    completed.group = Some("done".to_string());
    let mut pending = pending;
    pending.group = Some("remaining".to_string());
    let current = vec![completed, pending];

    let update = todo_telemetry_update(&previous, &current, &[], &TodoPlan::default());
    assert_eq!(update.todos_created, 0);
    assert_eq!(update.todos_completed, 0);
    assert_eq!(update.todos_abandoned, 0);
    assert_eq!(update.groups_completed, 1);
    assert_eq!(update.groups_total, 2);
}

#[test]
fn todo_telemetry_zero_state_is_all_zero_and_has_no_scores() {
    let update = todo_telemetry_update(&[], &[], &[], &TodoPlan::default());
    assert_eq!(update, crate::telemetry::TodoTelemetryUpdate::default());
}

/// Issue #695: after the agent moves to a new task and replaces the todo
/// list, goals from the finished task must not keep showing in the panel.
#[test]
fn prune_orphaned_goals_drops_goals_without_live_todos() {
    let goals = vec![
        goal(Some("old task"), crate::todo::FeedbackLoopState::Weak),
        goal(Some("new task"), crate::todo::FeedbackLoopState::Strong),
    ];
    let todos = vec![todo_in_group(Some("new task"), "1")];

    let pruned = prune_orphaned_goals(goals, &todos);

    assert_eq!(pruned.len(), 1);
    assert_eq!(pruned[0].group.as_deref(), Some("new task"));
}

#[test]
fn prune_orphaned_goals_keeps_ungrouped_goal_for_flat_list() {
    let goals = vec![goal(None, crate::todo::FeedbackLoopState::Usable)];
    let todos = vec![todo_in_group(None, "1")];

    assert_eq!(prune_orphaned_goals(goals, &todos).len(), 1);
}

#[test]
fn prune_orphaned_goals_keeps_everything_when_todo_list_is_empty() {
    // A goals-only write with no stored todos must not lose assessments.
    let goals = vec![
        goal(Some("a"), crate::todo::FeedbackLoopState::Absent),
        goal(None, crate::todo::FeedbackLoopState::Weak),
    ];
    assert_eq!(prune_orphaned_goals(goals, &[]).len(), 2);
}

#[test]
fn verification_updates_are_independent_and_histories_are_tool_owned() {
    use crate::todo::{DeliveryState as D, VerificationState as V};
    let update = |stored: &[TodoGoal], goal: Value| {
        merge_goals(stored, parse(json!({"goals": [goal]})).unwrap().goals)
    };
    let first = update(
        &[],
        json!({"delivery_state":"undelivered", "verification_state":"checked_in_isolation", "verification_state_history":["checked_end_to_end"]}),
    );
    assert_eq!(first[0].verification_state_history, [V::CheckedInIsolation]);
    let second = update(&first, json!({"delivery_state":"partially_delivered"}));
    assert_eq!(second[0].verification_state, Some(V::CheckedInIsolation));
    assert_eq!(
        second[0].verification_state_history,
        first[0].verification_state_history
    );
    assert_eq!(
        changed_goal_fields(first.first(), second.first()),
        [TodoGoalField::DeliveryState]
    );
    let third = update(
        &second,
        json!({"delivery_state":"partially_delivered", "verification_state":"checked_end_to_end"}),
    );
    assert_eq!(
        third[0].verification_state_history,
        [V::CheckedInIsolation, V::CheckedEndToEnd]
    );
    assert_eq!(
        third[0].delivery_state_history,
        [D::Undelivered, D::PartiallyDelivered]
    );
    assert_eq!(
        changed_goal_fields(second.first(), third.first()),
        [TodoGoalField::VerificationState]
    );
    assert!(
        parse(json!({"goals":[{"delivery_state":"delivered", "verification_state":"delivered"}]}))
            .is_err()
    );
}

#[test]
fn merge_goals_retains_unmentioned_goals() {
    let stored = vec![
        goal(Some("a"), crate::todo::FeedbackLoopState::Weak),
        goal(Some("b"), crate::todo::FeedbackLoopState::Strong),
    ];
    // Rewrite goal 'a', leave 'b' alone.
    let merged = merge_goals(
        &stored,
        Some(vec![goal(
            Some(" a "),
            crate::todo::FeedbackLoopState::Weak,
        )]),
    );
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].group.as_deref(), Some("a"));
    assert_eq!(
        merged[0].closed_feedback_loop,
        Some(crate::todo::FeedbackLoopState::Weak)
    );
    assert_eq!(merged[1].group.as_deref(), Some("b"));
    // No incoming goals: stored goals unchanged.
    assert_eq!(merge_goals(&stored, None).len(), 2);
}

#[test]
fn merge_plan_retains_stored_intent_when_update_omits_fields() {
    let stored = TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("make search feel instant".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Partial],
    };

    let merged = merge_plan(
        &stored,
        Some(TodoPlan {
            user_intention: None,
            understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
            ..Default::default()
        }),
    );
    assert_eq!(
        merged.user_intention.as_deref(),
        Some("make search feel instant")
    );
    assert_eq!(
        merged.understands_user_intent,
        Some(crate::todo::IntentUnderstanding::Partial)
    );

    // An omitted plan leaves the stored assessment untouched.
    assert_eq!(merge_plan(&stored, None), stored);
}

#[test]
fn plan_change_reports_only_updated_intent_fields() {
    let before = aligned_plan();
    let after = TodoPlan {
        user_intention: Some("understood better".to_string()),
        ..before.clone()
    };

    let change = plan_change(&before, &after).expect("intent change should be reported");
    assert_eq!(change.fields, vec![TodoPlanField::UserIntention]);
    assert_eq!(change.before.as_ref(), Some(&before));
    assert_eq!(change.after.as_ref(), Some(&after));
    assert!(plan_change(&before, &before).is_none());
}

fn open_todo(group: Option<&str>) -> TodoItem {
    TodoItem {
        id: "t1".to_string(),
        content: "work".to_string(),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        group: group.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn ownership_gate_output_preserves_the_saved_todo_card() {
    let todos = vec![open_todo(Some("ship"))];
    let plan = aligned_plan();
    let goals = vec![goal(Some("ship"), crate::todo::FeedbackLoopState::Closed)];
    let output = build_todo_output(
        todos.clone(),
        plan.clone(),
        goals.clone(),
        None,
        None,
        [crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE.to_string()],
    )
    .expect("ownership gate should produce a structured todo result");

    assert_eq!(output.title.as_deref(), Some("1 todos"));
    assert!(output.output.starts_with('['));
    assert!(output.output.contains("\"status\": \"in_progress\""));
    assert!(
        output
            .output
            .contains(crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE)
    );
    assert_eq!(
        output.metadata,
        Some(json!({"todos": todos, "plan": plan, "goals": goals}))
    );
}

#[path = "todo_execution_tests.rs"]
mod execution;

fn test_ctx(session_id: &str) -> ToolContext {
    ToolContext {
        session_id: session_id.to_string(),
        message_id: session_id.to_string(),
        tool_call_id: "call".to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

/// Field report: a goals-only write for a group whose todos had been replaced
/// returned normally and saved nothing, so the agent kept resending it.
#[test]
fn goal_updates_for_groups_without_todos_are_reported_not_silently_dropped() {
    let todos = vec![todo_in_group(Some("new task"), "1")];
    let incoming = vec![
        goal(Some("old task"), crate::todo::FeedbackLoopState::Closed),
        goal(Some("new task"), crate::todo::FeedbackLoopState::Strong),
        goal(Some(" old task "), crate::todo::FeedbackLoopState::Closed),
    ];
    let note = ignored_goal_groups_note(&incoming, &todos).expect("dropped goal must be reported");
    assert!(note.contains("ignored for \"old task\":"), "{note}");
    assert!(note.contains("Current groups: \"new task\"."), "{note}");

    assert_eq!(ignored_goal_groups_note(&incoming[1..2], &todos), None);
    // An empty list prunes nothing, so there is nothing to report.
    assert_eq!(ignored_goal_groups_note(&incoming, &[]), None);
    let flat = vec![todo_in_group(None, "1")];
    let note = ignored_goal_groups_note(&incoming[..1], &flat).unwrap();
    assert!(note.contains("Current groups: (ungrouped)."), "{note}");
}

#[path = "todo_hierarchy_order_tests.rs"]
mod todo_hierarchy_order_tests;
