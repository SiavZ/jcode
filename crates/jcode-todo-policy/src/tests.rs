// Purpose: Check running-task blocking, delivery thresholds, completion transitions and actionable ownership wording.
// Invariants: Retain grandfathered closures and distinguish missing metadata from explicit unfinished work and unsupported stops.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/tests.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// └── crates/jcode-todo-policy/src/tests/digest.rs
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages/tests.rs
// └── crates/jcode-todo-policy/src/reminder_tests.rs
use super::*;

#[test]
fn background_dependencies_block_only_for_running_ids() {
    let todo = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["task-a".into()],
        ..Default::default()
    };
    assert!(!todo_waits_on_running_task(&todo, |_| false));
    assert!(!todo_waits_on_running_task(&todo, |id| id == "other"));
    assert!(todo_waits_on_running_task(&todo, |id| id == "task-a"));
}

mod digest;

pub(super) fn todo(content: &str, status: &str, group: Option<&str>) -> TodoItem {
    TodoItem {
        content: content.to_string(),
        status: status.to_string(),
        priority: "high".to_string(),
        id: content.to_ascii_lowercase().replace(' ', "-"),
        group: group.map(str::to_string),
        lane_after: None,
        lane_owner: None,
        confidence: None,
        completion_confidence: None,
        confidence_history: Vec::new(),
        blocked_by: Vec::new(),
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    }
}

fn delivery_goal(group: Option<&str>, delivery: Option<DeliveryState>) -> TodoGoal {
    TodoGoal {
        group: group.map(str::to_string),
        delivery_state: delivery,
        autonomy: Some(Autonomy::NecessaryFollowthrough),
        iteration_maturity: Some(IterationMaturity::OutcomeReached),
        feedback_loop_relevance: Some(FeedbackLoopRelevance::Representative),
        feedback_loop_coverage: Some(FeedbackLoopCoverage::MainPaths),
        feedback_loop_traceability: Some(FeedbackLoopTraceability::Complete),
        ..Default::default()
    }
}

#[test]
fn newly_completed_group_requires_sufficient_delivery() {
    let previous = vec![todo("work", "in_progress", Some("ship"))];
    let completed = vec![todo("work", "completed", Some("ship"))];

    for delivery in [
        None,
        Some(DeliveryState::Undelivered),
        Some(DeliveryState::PartiallyDelivered),
    ] {
        assert!(!newly_completed_groups_have_sufficient_delivery(
            &previous,
            &completed,
            &[delivery_goal(Some("ship"), delivery)],
        ));
    }
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[delivery_goal(Some("ship"), Some(DeliveryState::Delivered))],
    ));
}

/// Difficulty and even end-to-end verification cannot substitute for delivery.
#[test]
fn difficulty_is_descriptive_and_never_raises_the_delivery_bar() {
    let previous = vec![todo("work", "in_progress", Some("ship"))];
    let completed = vec![todo("work", "completed", Some("ship"))];

    let mut hard = delivery_goal(Some("ship"), Some(DeliveryState::PartiallyDelivered));
    hard.verification_state = Some(VerificationState::CheckedEndToEnd);
    hard.difficulty = Some(Difficulty::Hard);
    hard.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceAligned);
    hard.feedback_loop_coverage = Some(FeedbackLoopCoverage::EdgeAndIntegrationPaths);
    assert!(!newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[hard.clone()],
    ));
    hard.delivery_state = Some(DeliveryState::Delivered);
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[hard],
    ));

    // Delivered work passes regardless of difficulty.
    for difficulty in [None, Some(Difficulty::Trivial), Some(Difficulty::Routine)] {
        let mut goal = delivery_goal(Some("ship"), Some(DeliveryState::Delivered));
        goal.difficulty = difficulty;
        assert!(newly_completed_groups_have_sufficient_delivery(
            &previous,
            &completed,
            &[goal],
        ));
    }

    assert_eq!(
        required_delivery_state(Some(Difficulty::Involved)),
        DeliveryState::Delivered
    );
    assert_eq!(required_delivery_state(None), DeliveryState::Delivered);
}

#[test]
fn feedback_loop_completion_bar_scales_at_involved_difficulty() {
    let mut ordinary = delivery_goal(None, Some(DeliveryState::Delivered));
    assert!(delivery_state_passes(&ordinary));
    ordinary.feedback_loop_relevance = Some(FeedbackLoopRelevance::Indirect);
    assert!(!delivery_state_passes(&ordinary));
    ordinary.feedback_loop_relevance = Some(FeedbackLoopRelevance::Representative);
    ordinary.feedback_loop_coverage = Some(FeedbackLoopCoverage::Narrow);
    assert!(!delivery_state_passes(&ordinary));

    let mut involved = delivery_goal(None, Some(DeliveryState::Delivered));
    involved.difficulty = Some(Difficulty::Involved);
    assert!(!delivery_state_passes(&involved));
    involved.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceAligned);
    involved.feedback_loop_coverage = Some(FeedbackLoopCoverage::EdgeAndIntegrationPaths);
    assert!(delivery_state_passes(&involved));

    involved.feedback_loop_relevance = None;
    assert!(!delivery_state_passes(&involved));
    involved.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceAligned);
    involved.feedback_loop_coverage = None;
    assert!(!delivery_state_passes(&involved));
}

#[test]
fn feedback_loop_traceability_scales_at_involved_difficulty() {
    let mut goal = delivery_goal(None, Some(DeliveryState::Delivered));
    goal.feedback_loop_traceability = Some(FeedbackLoopTraceability::Partial);
    assert!(delivery_state_passes(&goal));

    goal.difficulty = Some(Difficulty::Involved);
    goal.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceAligned);
    goal.feedback_loop_coverage = Some(FeedbackLoopCoverage::EdgeAndIntegrationPaths);
    assert!(!delivery_state_passes(&goal));

    goal.feedback_loop_traceability = Some(FeedbackLoopTraceability::Complete);
    assert!(delivery_state_passes(&goal));
    goal.feedback_loop_traceability = None;
    assert!(!delivery_state_passes(&goal));
}

#[test]
fn research_completion_requires_stopping_evidence() {
    let previous = vec![todo("work", "in_progress", Some("ship"))];
    let completed = vec![todo("work", "completed", Some("ship"))];
    let mut goal = delivery_goal(Some("ship"), Some(DeliveryState::Delivered));
    goal.difficulty = Some(Difficulty::Research);
    goal.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceAligned);
    goal.feedback_loop_coverage = Some(FeedbackLoopCoverage::EdgeAndIntegrationPaths);
    goal.iteration_maturity = Some(IterationMaturity::PlateauConfirmed);

    assert!(!newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[goal.clone()],
    ));
    goal.stopping_evidence =
        Some("Three materially different approaches plateaued at the same score".to_string());
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[goal],
    ));
}

#[test]
fn autonomy_requires_necessary_followthrough_at_completion() {
    let previous = vec![todo("work", "in_progress", Some("ship"))];
    let completed = vec![todo("work", "completed", Some("ship"))];
    for autonomy in [None, Some(Autonomy::RequestedOnly)] {
        let mut goal = delivery_goal(Some("ship"), Some(DeliveryState::Delivered));
        goal.autonomy = autonomy;
        assert!(!newly_completed_groups_have_sufficient_delivery(
            &previous,
            &completed,
            &[goal],
        ));
    }
    for autonomy in [
        Autonomy::NecessaryFollowthrough,
        Autonomy::Proactive,
        Autonomy::Stewardship,
    ] {
        let mut goal = delivery_goal(Some("ship"), Some(DeliveryState::Delivered));
        goal.autonomy = Some(autonomy);
        assert!(newly_completed_groups_have_sufficient_delivery(
            &previous,
            &completed,
            &[goal],
        ));
    }
}

#[test]
fn iteration_maturity_requires_terminal_basis_and_supporting_evidence() {
    let previous = vec![todo("work", "in_progress", Some("search"))];
    let completed = vec![todo("work", "completed", Some("search"))];
    for maturity in [
        None,
        Some(IterationMaturity::NotStarted),
        Some(IterationMaturity::Exploring),
        Some(IterationMaturity::Improving),
        Some(IterationMaturity::PlateauUnproven),
    ] {
        let mut goal = delivery_goal(Some("search"), Some(DeliveryState::Delivered));
        goal.iteration_maturity = maturity;
        assert!(!newly_completed_groups_have_sufficient_delivery(
            &previous,
            &completed,
            &[goal],
        ));
    }

    let mut plateau = delivery_goal(Some("search"), Some(DeliveryState::Delivered));
    plateau.iteration_maturity = Some(IterationMaturity::PlateauConfirmed);
    assert!(!newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[plateau.clone()],
    ));
    plateau.stopping_evidence =
        Some("Two distinct post-best approaches regressed under the same benchmark".to_string());
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[plateau],
    ));

    let outcome = delivery_goal(Some("search"), Some(DeliveryState::Delivered));
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[outcome],
    ));
}

#[test]
fn delivery_is_not_required_before_group_completion() {
    let previous = vec![todo("work", "pending", Some("ship"))];
    let in_progress = vec![todo("work", "in_progress", Some("ship"))];

    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &in_progress,
        &[],
    ));
}

#[test]
fn delivery_gate_normalizes_groups_and_supports_ungrouped_work() {
    let previous = vec![todo("work", "in_progress", Some(" ship "))];
    let completed = vec![todo("work", "completed", Some("ship"))];
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[delivery_goal(Some(" ship"), Some(DeliveryState::Delivered))],
    ));

    let previous = vec![todo("work", "in_progress", None)];
    let completed = vec![todo("work", "completed", None)];
    assert!(newly_completed_groups_have_sufficient_delivery(
        &previous,
        &completed,
        &[delivery_goal(None, Some(DeliveryState::Delivered))],
    ));
}

/// The turn-finish gate must tell the model how to clear it without implying
/// that the todo write which triggered the check was discarded.
#[test]
fn ownership_message_names_the_field_that_must_be_raised() {
    assert!(TODO_OWNERSHIP_CONTINUATION_MESSAGE.contains("Continue the work below"));
    for private_calibration in [
        "necessary_followthrough",
        "outcome_reached",
        "plateau_confirmed",
        "budget_exhausted",
    ] {
        assert!(!TODO_OWNERSHIP_CONTINUATION_MESSAGE.contains(private_calibration));
    }
    assert!(
        TODO_OWNERSHIP_CONTINUATION_MESSAGE.contains("Keep the todo up to date"),
        "the ownership nudge must say how to update the assessment"
    );
    assert!(
        !TODO_OWNERSHIP_CONTINUATION_MESSAGE.contains("rejected")
            && !TODO_OWNERSHIP_CONTINUATION_MESSAGE.contains("unchanged"),
        "the turn-finish nudge must not claim the already-saved write was discarded"
    );
    assert!(TODO_COMPLETION_CONTINUATION_MESSAGE.contains("more validation"));
}

#[test]
fn ownership_continuation_identifies_each_failing_field_and_goal() {
    let todos = vec![todo("work", "completed", Some("ship"))];
    let mut goal = delivery_goal(Some("ship"), Some(DeliveryState::PartiallyDelivered));
    goal.autonomy = Some(Autonomy::RequestedOnly);
    goal.iteration_maturity = Some(IterationMaturity::PlateauConfirmed);
    goal.stopping_evidence = None;

    let message = build_todo_ownership_continuation_message(&todos, &[goal]);
    assert!(message.contains("Goal \"ship\""));
    assert!(message.contains("deliver the requested outcome"));
    assert!(!message.contains("ownership of the necessary follow-through"));
    assert!(message.contains("evidence about whether the work should stop"));
    assert!(!message.contains("workflow_validated"));
    assert!(!message.contains("necessary_followthrough"));
    assert!(!message.contains("outcome_reached"));
    // PlateauConfirmed is terminal, so it must not also be diagnosed as an
    // iteration_maturity failure. Its missing evidence is the exact defect.
    assert!(!message.contains("remaining hypotheses"));
    assert!(is_auto_poke_message(&message));
}

#[test]
fn ownership_continuation_does_not_invent_work_for_missing_assessments() {
    let todos = vec![todo("work", "completed", Some("ship"))];
    let message = build_todo_ownership_continuation_message(&todos, &[]);
    assert_eq!(message, TODO_OWNERSHIP_CONTINUATION_MESSAGE);
}

#[test]
fn completed_groups_require_sufficient_delivery_at_turn_finish() {
    let incomplete = vec![todo("work", "in_progress", Some("ship"))];
    assert!(completed_groups_have_sufficient_delivery(&incomplete, &[]));

    let completed = vec![todo("work", "completed", Some("ship"))];
    for delivery in [
        Some(DeliveryState::Undelivered),
        Some(DeliveryState::PartiallyDelivered),
    ] {
        assert!(!completed_groups_have_sufficient_delivery(
            &completed,
            &[delivery_goal(Some("ship"), delivery)],
        ));
    }
    assert!(completed_groups_have_sufficient_delivery(
        &completed,
        &[delivery_goal(Some("ship"), Some(DeliveryState::Delivered))],
    ));
}

#[test]
fn ownership_gate_does_not_turn_assessment_metadata_into_more_work() {
    let todos = [todo("work", "completed", None)];
    assert!(completed_groups_have_sufficient_delivery(&todos, &[]));
    assert!(completed_groups_have_sufficient_delivery(
        &todos,
        &[TodoGoal::default()]
    ));
    let mut goal = delivery_goal(None, Some(DeliveryState::Delivered));
    goal.autonomy = Some(Autonomy::RequestedOnly);
    goal.difficulty = Some(Difficulty::Hard);
    goal.feedback_loop_traceability = Some(FeedbackLoopTraceability::Partial);
    assert!(
        !delivery_state_passes(&goal),
        "strict quality assessment is preserved"
    );
    assert!(completed_groups_have_sufficient_delivery(
        &todos,
        &[goal.clone()]
    ));
    assert_eq!(
        build_todo_ownership_continuation_message(&todos, &[goal]),
        TODO_OWNERSHIP_CONTINUATION_MESSAGE
    );
}

#[test]
fn ownership_gate_respects_documented_stops_but_not_unsupported_ones() {
    let todos = [todo("work", "completed", None)];
    for maturity in [
        IterationMaturity::ConstraintsExhausted,
        IterationMaturity::BudgetExhausted,
        IterationMaturity::PlateauConfirmed,
    ] {
        let mut goal = delivery_goal(None, Some(DeliveryState::PartiallyDelivered));
        goal.iteration_maturity = Some(maturity);
        goal.feedback_loop_relevance = Some(FeedbackLoopRelevance::AcceptanceBlocked);
        for evidence in [None, Some("".into()), Some("  ".into())] {
            goal.stopping_evidence = evidence;
            assert!(!completed_groups_have_sufficient_delivery(
                &todos,
                &[goal.clone()]
            ));
            assert!(
                build_todo_ownership_continuation_message(&todos, &[goal.clone()])
                    .contains("whether the work should stop")
            );
        }
        goal.stopping_evidence =
            Some("Available checks ran, the remaining path is unavailable.".into());
        assert!(completed_groups_have_sufficient_delivery(
            &todos,
            &[goal.clone()]
        ));
        assert_eq!(
            build_todo_ownership_continuation_message(&todos, &[goal]),
            TODO_OWNERSHIP_CONTINUATION_MESSAGE
        );
    }
}

#[test]
fn ownership_gate_still_names_explicit_unfinished_work_only() {
    let todos = [
        todo("work", "completed", Some(" unfinished ")),
        todo("done", "completed", Some("done")),
        todo("open", "in_progress", Some("open")),
    ];
    let mut unfinished = delivery_goal(Some("unfinished"), None);
    unfinished.iteration_maturity = Some(IterationMaturity::Improving);
    let goals = [
        unfinished,
        delivery_goal(Some("done"), Some(DeliveryState::Delivered)),
        delivery_goal(Some("open"), Some(DeliveryState::Undelivered)),
    ];
    assert!(!completed_groups_have_sufficient_delivery(&todos, &goals));
    let message = build_todo_ownership_continuation_message(&todos, &goals);
    assert!(message.contains("Goal \"unfinished\": keep iterating"));
    assert!(!message.contains("Goal \"done\""));
    assert!(!message.contains("Goal \"open\""));
    assert!(!message.contains("deliver the requested outcome"));
}

#[test]
fn ownership_followup_is_stable_across_todo_order_and_evidence_wording() {
    let mut todos = [
        todo("b", "completed", Some("b")),
        todo("a", "completed", Some("a")),
    ];
    let mut goals = [
        delivery_goal(Some("b"), Some(DeliveryState::PartiallyDelivered)),
        delivery_goal(Some("a"), Some(DeliveryState::Undelivered)),
    ];
    let message = build_todo_ownership_continuation_message(&todos, &goals);
    todos.reverse();
    goals.reverse();
    goals[0].stopping_evidence = Some("Rephrased the same assessment".into());
    assert_eq!(
        build_todo_ownership_continuation_message(&todos, &goals),
        message
    );
}

#[test]
fn delivery_gate_grandfathers_preexisting_completed_groups() {
    let completed = vec![todo("legacy", "completed", Some("legacy"))];
    assert!(newly_completed_groups_have_sufficient_delivery(
        &completed,
        &completed,
        &[],
    ));
}
