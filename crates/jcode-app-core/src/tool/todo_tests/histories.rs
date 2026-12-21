// Purpose: Check that plan, goal and confidence histories are tool-maintained, omitted goal fields inherit stored values and pre-rename keys still load.
// Invariants: Model-supplied histories are discarded, repeated states add no entry and completion adds one final confidence observation.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests/histories.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_quality_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/todo.rs
// └── external: serde_json [test]
use super::*;

/// Tool-owned histories are the substrate the turn-end digest reasons over,
/// so a model-supplied trail must not be able to fabricate a climb.
#[test]
fn plan_and_goal_score_histories_are_tool_maintained() {
    let stored = TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("ship it".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Partial],
    };
    let merged = merge_plan(
        &stored,
        Some(TodoPlan {
            understands_user_intent: Some(crate::todo::IntentUnderstanding::Clear),
            // Forged trail: discarded in favor of the stored one.
            understands_user_intent_history: vec![
                crate::todo::IntentUnderstanding::Uncertain,
                crate::todo::IntentUnderstanding::Uncertain,
                crate::todo::IntentUnderstanding::Uncertain,
            ],
            ..Default::default()
        }),
    );
    assert_eq!(
        merged.understands_user_intent_history,
        vec![
            crate::todo::IntentUnderstanding::Partial,
            crate::todo::IntentUnderstanding::Clear
        ]
    );
    assert_eq!(merged.user_intention.as_deref(), Some("ship it"));

    // Re-sending the same state does not manufacture an extra step.
    let merged = merge_plan(
        &merged,
        Some(TodoPlan {
            understands_user_intent: Some(crate::todo::IntentUnderstanding::Clear),
            ..Default::default()
        }),
    );
    assert_eq!(
        merged.understands_user_intent_history,
        vec![
            crate::todo::IntentUnderstanding::Partial,
            crate::todo::IntentUnderstanding::Clear
        ]
    );

    let stored_goals = merge_goals(
        &[],
        Some(vec![TodoGoal {
            group: Some("perf".to_string()),
            closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Usable),
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Indirect),
            feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::Narrow),
            ..Default::default()
        }]),
    );
    assert_eq!(
        stored_goals[0].closed_feedback_loop_history,
        vec![crate::todo::FeedbackLoopState::Usable]
    );
    let merged_goals = merge_goals(
        &stored_goals,
        Some(vec![TodoGoal {
            group: Some("perf".to_string()),
            closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::AcceptanceAligned),
            feedback_loop_relevance_history: vec![
                crate::todo::FeedbackLoopRelevance::AcceptanceAligned,
            ],
            feedback_loop_coverage: Some(
                crate::todo::FeedbackLoopCoverage::EdgeAndIntegrationPaths,
            ),
            feedback_loop_coverage_history: vec![
                crate::todo::FeedbackLoopCoverage::EdgeAndIntegrationPaths,
            ],
            ..Default::default()
        }]),
    );
    assert_eq!(
        merged_goals[0].closed_feedback_loop_history,
        vec![
            crate::todo::FeedbackLoopState::Usable,
            crate::todo::FeedbackLoopState::Strong
        ]
    );
    assert_eq!(
        merged_goals[0].feedback_loop_relevance_history,
        vec![
            crate::todo::FeedbackLoopRelevance::Indirect,
            crate::todo::FeedbackLoopRelevance::AcceptanceAligned,
        ]
    );
    assert_eq!(
        merged_goals[0].feedback_loop_coverage_history,
        vec![
            crate::todo::FeedbackLoopCoverage::Narrow,
            crate::todo::FeedbackLoopCoverage::EdgeAndIntegrationPaths,
        ]
    );
}

/// A write that revises one assessment must not erase the others, or the
/// digest would read a stale `None` and re-raise a resolved point.
#[test]
fn omitted_goal_fields_inherit_the_stored_assessment() {
    let stored = merge_goals(
        &[],
        Some(vec![TodoGoal {
            group: Some("perf".to_string()),
            closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Closed),
            feedback_loop: Some("cargo bench".to_string()),
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
            feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
            delivery_state: Some(crate::todo::DeliveryState::Delivered),
            ..Default::default()
        }]),
    );
    let merged = merge_goals(
        &stored,
        Some(vec![TodoGoal {
            group: Some("perf".to_string()),
            ..Default::default()
        }]),
    );
    assert_eq!(
        merged[0].closed_feedback_loop,
        Some(crate::todo::FeedbackLoopState::Closed)
    );
    assert_eq!(merged[0].feedback_loop.as_deref(), Some("cargo bench"));
    assert_eq!(
        merged[0].feedback_loop_relevance,
        Some(crate::todo::FeedbackLoopRelevance::Representative)
    );
    assert_eq!(
        merged[0].feedback_loop_coverage,
        Some(crate::todo::FeedbackLoopCoverage::MainPaths)
    );
    assert_eq!(
        merged[0].delivery_state,
        Some(crate::todo::DeliveryState::Delivered)
    );
}

#[test]
fn garbage_string_still_errors() {
    assert!(parse(json!({"todos": "not json at all"})).is_err());
}

/// Sessions and model calls written before the rename carry
/// `hill_climbability`. Those must keep loading, or resuming an old session
/// silently drops its goal assessments and re-raises resolved gate points.
#[test]
fn pre_rename_hill_climbability_keys_still_load() {
    let goal: crate::todo::TodoGoal = serde_json::from_value(json!({
        "group": "optimize grep",
        "hill_climbability": "strong",
        "hill_climbability_history": ["usable", "strong"],
        "feedback_loop": "cargo bench grep"
    }))
    .expect("the pre-rename key must still deserialize");
    assert_eq!(
        goal.closed_feedback_loop,
        Some(crate::todo::FeedbackLoopState::Strong)
    );
    assert_eq!(
        goal.closed_feedback_loop_history,
        vec![
            crate::todo::FeedbackLoopState::Usable,
            crate::todo::FeedbackLoopState::Strong
        ]
    );

    assert_eq!(goal.delivery_state, None);

    let goals = parse(json!({
        "goals": [{"delivery_state": "not_started", "group": "optimize grep", "hill_climbability": "strong", "feedback_loop": "bench"}]
    }))
    .expect("a pre-rename tool call must still parse")
    .goals
    .expect("goals should be present");
    assert_eq!(
        goals[0].closed_feedback_loop,
        Some(crate::todo::FeedbackLoopState::Strong)
    );
}

use crate::todo::ConfidenceState as CS;

fn history_todo(id: &str, confidence: Option<CS>, history: Vec<CS>) -> TodoItem {
    TodoItem {
        id: id.to_string(),
        content: format!("todo {id}"),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        confidence,
        confidence_history: history,
        ..Default::default()
    }
}

#[test]
fn confidence_history_appends_changes_and_skips_repeats() {
    let previous = vec![history_todo("1", Some(CS::Plausible), vec![CS::Plausible])];
    // Same confidence again: no new entry.
    let mut incoming = vec![history_todo("1", Some(CS::Plausible), Vec::new())];
    merge_confidence_history(&previous, &mut incoming);
    assert_eq!(incoming[0].confidence_history, vec![CS::Plausible]);
    // Raised confidence: appended.
    let mut incoming = vec![history_todo("1", Some(CS::Validated), Vec::new())];
    merge_confidence_history(&previous, &mut incoming);
    assert_eq!(
        incoming[0].confidence_history,
        vec![CS::Plausible, CS::Validated]
    );
}

#[test]
fn confidence_history_records_completion_confidence() {
    let previous = vec![history_todo("1", Some(CS::Plausible), vec![CS::Plausible])];
    let mut done = history_todo("1", Some(CS::Verified), Vec::new());
    done.status = "completed".to_string();
    done.completion_confidence = Some(CS::Verified);
    let mut incoming = vec![done];
    merge_confidence_history(&previous, &mut incoming);
    // 75 (planning) -> 100 (final bulk stamp): the spike stays visible.
    assert_eq!(
        incoming[0].confidence_history,
        vec![CS::Plausible, CS::Verified]
    );
}

#[test]
fn completion_write_contributes_only_one_final_confidence_observation() {
    let previous = vec![history_todo("1", Some(CS::Plausible), vec![CS::Plausible])];
    let mut done = history_todo("1", Some(CS::Plausible), Vec::new());
    done.status = "completed".to_string();
    done.completion_confidence = Some(CS::Verified);

    let mut incoming = vec![done];
    merge_confidence_history(&previous, &mut incoming);

    assert_eq!(
        incoming[0].confidence_history,
        vec![CS::Plausible, CS::Verified]
    );
}

#[test]
fn confidence_history_seeds_legacy_todos_before_completion() {
    let previous = vec![history_todo("1", Some(CS::Plausible), Vec::new())];
    let mut done = history_todo("1", Some(CS::Plausible), Vec::new());
    done.status = "completed".to_string();
    done.completion_confidence = Some(CS::Verified);

    let mut incoming = vec![done];
    merge_confidence_history(&previous, &mut incoming);

    assert_eq!(
        incoming[0].confidence_history,
        vec![CS::Plausible, CS::Verified]
    );
}

#[test]
fn confidence_history_ignores_model_supplied_history_for_new_todos() {
    let mut incoming = vec![history_todo(
        "9",
        Some(CS::Plausible),
        vec![CS::Speculative, CS::Verified],
    )];
    merge_confidence_history(&[], &mut incoming);
    assert_eq!(incoming[0].confidence_history, vec![CS::Plausible]);
}
