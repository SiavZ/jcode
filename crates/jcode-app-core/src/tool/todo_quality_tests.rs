// Purpose: Exercise assessment diffs and deferred observations for active, newly closed and previously closed groups.
// Invariants: Observe newly closed groups once and reserve immediate continuation for severe first intent failures.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_quality_tests.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/histories.rs
// ├── crates/jcode-base/src/todo.rs
// └── external: std [test]
use super::*;

#[test]
fn goal_changes_include_only_updated_quality_fields() {
    let before = TodoGoal {
        group: Some("search".to_string()),
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
        feedback_loop: Some("Run one benchmark".to_string()),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Indirect),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::Narrow),
        delivery_state: None,
        ..Default::default()
    };
    let after = TodoGoal {
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Closed),
        feedback_loop: Some("Run five benchmarks and compare p50".to_string()),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
        ..before.clone()
    };

    let changes = goal_changes(std::slice::from_ref(&before), std::slice::from_ref(&after));

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].before.as_ref(), Some(&before));
    assert_eq!(changes[0].after.as_ref(), Some(&after));
    assert_eq!(
        changes[0].fields,
        vec![
            TodoGoalField::ClosedFeedbackLoop,
            TodoGoalField::FeedbackLoop,
            TodoGoalField::FeedbackLoopRelevance,
            TodoGoalField::FeedbackLoopCoverage,
        ]
    );
}

/// The core behavior change: a low score records an observation for the
/// turn-end digest instead of interrupting the write, and repeated writes
/// do not re-interrupt.
#[test]
fn low_open_goal_records_an_observation_without_interrupting() {
    let todos = vec![open_todo(Some("design"))];
    let plan = aligned_plan();
    let goals = vec![
        goal(Some("design"), crate::todo::FeedbackLoopState::Strong),
        goal(Some("perf"), crate::todo::FeedbackLoopState::Closed),
    ];
    let (observations, nudges) = record_reframe_observations(&plan, &goals, &todos, &[]);

    assert!(
        nudges.is_empty(),
        "a low closed feedback loop score must not interrupt the write"
    );
    assert_eq!(
        observations,
        vec![GateObservation {
            kind: GateObservationKind::ClosedFeedbackLoop,
            group: Some("design".to_string()),
            state: Some("strong".to_string()),
        }]
    );
    // A subsequent write still records, still does not interrupt.
    let (again, nudges) = record_reframe_observations(&plan, &goals, &todos, &[]);
    assert_eq!(again, observations);
    assert!(nudges.is_empty());
}

#[test]
fn low_intent_is_plan_level_and_independent_of_goals() {
    let todos = vec![open_todo(Some("coverage"))];
    let plan = TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("partially understood".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Partial],
    };
    let (observations, nudges) = record_reframe_observations(
        &plan,
        &[goal(
            Some("coverage"),
            crate::todo::FeedbackLoopState::Closed,
        )],
        &todos,
        &[],
    );

    assert_eq!(
        observations,
        vec![GateObservation {
            kind: GateObservationKind::IntentUnderstanding,
            group: None,
            state: Some("partial".to_string()),
        }]
    );
    // 95 is below threshold but nowhere near severe, so exploration is
    // given the chance to resolve it rather than being interrupted.
    assert!(nudges.is_empty());
}

/// The single retained immediate nudge: the agent's first plan write says it
/// does not understand the task at all, and a whole turn of wrong work
/// cannot be undone at turn end.
#[test]
fn severely_low_first_intent_still_nudges_immediately() {
    let todos = vec![open_todo(None)];
    let plan = TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("guessing".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Uncertain),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Uncertain],
    };
    let (_, nudges) = record_reframe_observations(&plan, &[], &todos, &[]);
    assert_eq!(nudges, vec![TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE]);
    assert!(!nudges[0].contains("40"));
    assert!(!nudges[0].to_ascii_lowercase().contains("threshold"));

    // Once the plan has a history, the same severe score is deferred to the
    // digest rather than nudged again on every write.
    let later = TodoPlan {
        understands_user_intent_history: vec![
            crate::todo::IntentUnderstanding::Uncertain,
            crate::todo::IntentUnderstanding::Uncertain,
        ],
        ..plan
    };
    let (_, nudges) = record_reframe_observations(&later, &[], &todos, &[]);
    assert!(nudges.is_empty());
}

/// Work that was already complete before this write is grandfathered: the
/// turn cannot go back and improve a loop over work it did not do.
#[test]
fn work_already_closed_before_this_write_records_nothing() {
    let mut done = open_todo(None);
    done.status = "completed".to_string();
    let already = vec![done.clone()];
    let (observations, nudges) = record_reframe_observations(
        &TodoPlan::default(),
        &[goal(None, crate::todo::FeedbackLoopState::Absent)],
        &already,
        &already,
    );
    assert!(observations.is_empty());
    assert!(nudges.is_empty());
}

/// A group created and finished in one write must still be observed. This is
/// where a weak feedback loop hides best: declare it done in one step and no
/// "still open" check ever sees it.
#[test]
fn a_group_closed_by_this_write_is_still_observed() {
    let mut done = open_todo(Some("one shot"));
    done.status = "completed".to_string();
    let (observations, nudges) = record_reframe_observations(
        &aligned_plan(),
        &[goal(Some("one shot"), crate::todo::FeedbackLoopState::Weak)],
        &[done],
        &[],
    );
    assert!(nudges.is_empty());
    assert_eq!(
        observations,
        vec![GateObservation {
            kind: GateObservationKind::ClosedFeedbackLoop,
            group: Some("one shot".to_string()),
            state: Some("weak".to_string()),
        }]
    );
}

#[test]
fn both_weak_links_are_recorded_independently() {
    let todos = vec![open_todo(Some("coverage"))];
    let plan = TodoPlan {
        future_work: vec![],
        title: None,
        user_intention: Some("partially understood".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        understands_user_intent_history: vec![crate::todo::IntentUnderstanding::Partial],
    };
    let (observations, _) = record_reframe_observations(
        &plan,
        &[goal(
            Some("coverage"),
            crate::todo::FeedbackLoopState::Strong,
        )],
        &todos,
        &[],
    );
    assert_eq!(
        observations
            .iter()
            .map(|observation| observation.kind)
            .collect::<Vec<_>>(),
        vec![
            GateObservationKind::IntentUnderstanding,
            GateObservationKind::ClosedFeedbackLoop,
        ]
    );
}

#[test]
fn missing_quality_scores_still_record_observations() {
    let todos = vec![open_todo(Some("coverage"))];
    let mut goal = goal(Some("coverage"), crate::todo::FeedbackLoopState::Closed);
    goal.closed_feedback_loop = None;

    let (observations, _) = record_reframe_observations(&TodoPlan::default(), &[goal], &todos, &[]);
    assert_eq!(
        observations
            .iter()
            .map(|observation| observation.kind)
            .collect::<Vec<_>>(),
        vec![
            GateObservationKind::IntentUnderstanding,
            GateObservationKind::ClosedFeedbackLoop,
        ]
    );
}

/// Groups already complete before this write are grandfathered, so a
/// long-lived session does not re-flag work from previous turns.
#[test]
fn observations_skip_goals_closed_in_an_earlier_write() {
    let mut done = open_todo(Some("legacy"));
    done.status = "completed".to_string();
    let already = vec![done];
    let goals = vec![goal(Some("legacy"), crate::todo::FeedbackLoopState::Absent)];
    let (observations, _) =
        record_reframe_observations(&aligned_plan(), &goals, &already, &already);
    assert!(observations.is_empty());
}

#[test]
fn observations_cover_the_ungrouped_implicit_goal() {
    let todos = vec![open_todo(None)];
    let goals = vec![goal(None, crate::todo::FeedbackLoopState::Absent)];
    let (observations, _) = record_reframe_observations(&aligned_plan(), &goals, &todos, &[]);
    assert_eq!(
        observations,
        vec![GateObservation {
            kind: GateObservationKind::ClosedFeedbackLoop,
            group: None,
            state: Some("absent".to_string()),
        }]
    );
}

#[path = "todo_tests/histories.rs"]
mod histories;
