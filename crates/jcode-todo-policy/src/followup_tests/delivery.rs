// Purpose: Check optional reviews and explicit undelivered goals before and after new work or a final answer.
// Invariants: Respect cancellation and documented stops while keeping an independent undelivered goal actionable.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// └── crates/jcode-todo-policy/src/followup_tests.rs
use super::*;

#[test]
fn completed_work_skips_digest_and_runs_validation_then_final_response_once() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    policy.gate_digest_delivered = true;
    let mut state = TodoSnapshot {
        todos: vec![done("ship", ConfidenceState::Plausible)],
        plan: TodoPlan {
            understands_user_intent: Some(IntentUnderstanding::Clear),
            ..Default::default()
        },
        gate_observations: vec![GateObservation {
            kind: GateObservationKind::IntentUnderstanding,
            group: None,
            state: Some("partial".into()),
        }],
        ..Default::default()
    };

    let validation = policy.decide(&state);
    assert!(validation.effects.clear_gate_observations);
    state.gate_observations.clear();
    assert_eq!(kind(&validation), Some(FollowUpKind::CompletionValidation));
    assert!(validation.follow_up.unwrap().message.contains("\"ship\""));

    state.todos = vec![done("ship", ConfidenceState::Verified)];
    let final_response = policy.decide(&state);
    assert_eq!(kind(&final_response), Some(FollowUpKind::FinalResponse));
    assert!(final_response.follow_up.unwrap().notice.is_empty());
    // The final-response turn itself must not trigger another cycle.
    assert_eq!(policy.decide(&state), Decision::default());
    // New work starts a fresh cycle.
    state.todos.push(todo("follow-up", "pending"));
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn default_policy_skips_all_quality_reviews_but_keeps_open_work_pokes() {
    let mut spiked = done("ship", ConfidenceState::Verified);
    spiked.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];
    for item in [spiked, done("ship", ConfidenceState::Speculative)] {
        let state = TodoSnapshot {
            todos: vec![item],
            goals: vec![TodoGoal {
                delivery_state: Some(DeliveryState::Delivered),
                ..Default::default()
            }],
            long_session_review_due: true,
            ..Default::default()
        };
        let mut policy = FollowUpPolicy::new(true);
        assert_eq!(policy.decide_after_turn(&state, true), Decision::default());
        assert_eq!(policy.decide(&state), Decision::default());
        let open = TodoSnapshot {
            todos: vec![todo("continue", "pending")],
            long_session_review_due: true,
            ..Default::default()
        };
        assert_eq!(
            kind(&policy.decide(&open)),
            Some(FollowUpKind::IncompleteTodos)
        );
    }
}

#[test]
fn default_delivery_poke_tracks_outcome_even_after_final_answer_or_without_items() {
    for todos in [vec![], vec![done("attempt", ConfidenceState::Verified)]] {
        let mut policy = FollowUpPolicy::new(true);
        let mut s = snapshot(todos);
        s.goals.push(TodoGoal {
            verification_state: Some(crate::VerificationState::CheckedEndToEnd),
            ..Default::default()
        });
        for state in [
            DeliveryState::Undelivered,
            DeliveryState::PartiallyDelivered,
        ] {
            s.goals[0].delivery_state = Some(state);
            let poke = policy.decide_after_turn(&s, true).follow_up.unwrap();
            assert_eq!(poke.kind, FollowUpKind::Ownership);
            assert!(poke.message.contains("still undelivered"));
            assert!(
                policy.decide(&s).follow_up.is_none(),
                "unchanged gap must not loop"
            );
        }
        s.goals[0].delivery_state = Some(DeliveryState::Delivered);
        assert!(policy.decide_after_turn(&s, true).follow_up.is_none());
    }
}

#[test]
fn default_delivery_poke_respects_stops_cancellation_and_opt_out() {
    let goal = TodoGoal {
        delivery_state: Some(DeliveryState::PartiallyDelivered),
        ..Default::default()
    };
    let mut s = snapshot(vec![todo("withdrawn", "cancelled")]);
    s.goals.push(goal.clone());
    assert!(
        FollowUpPolicy::new(true)
            .decide_after_turn(&s, true)
            .follow_up
            .is_none()
    );
    s.todos.clear();
    assert!(FollowUpPolicy::new(false).decide(&s).follow_up.is_none());
    s.goals[0].cannot_complete = Some("source no longer exists".into());
    assert!(FollowUpPolicy::new(true).decide(&s).follow_up.is_none());
    s.goals[0] = TodoGoal {
        iteration_maturity: Some(crate::IterationMaturity::PlateauConfirmed),
        stopping_evidence: Some("one approach plateaued; next approach remains".into()),
        ..goal.clone()
    };
    assert_eq!(
        kind(&FollowUpPolicy::new(true).decide(&s)),
        Some(FollowUpKind::Ownership)
    );
    s.goals[0] = TodoGoal {
        iteration_maturity: Some(crate::IterationMaturity::BudgetExhausted),
        stopping_evidence: Some("user's time limit reached".into()),
        ..goal
    };
    assert_eq!(
        kind(&FollowUpPolicy::new(true).decide(&s)),
        Some(FollowUpKind::Ownership)
    );
    s.goals[0].stopping_evidence = None;
    assert_eq!(
        kind(&FollowUpPolicy::new(true).decide(&s)),
        Some(FollowUpKind::Ownership)
    );
}

#[test]
fn delivery_poke_continues_after_new_completed_todos_even_when_still_partially_delivered() {
    let mut policy = FollowUpPolicy::new(true);
    let mut s = snapshot(vec![done("phase 1", ConfidenceState::Verified)]);
    s.todos[0].group = Some("graph integration".into());
    s.goals.push(TodoGoal {
        group: Some("graph integration".into()),
        delivery_state: Some(DeliveryState::PartiallyDelivered),
        verification_state: Some(crate::VerificationState::CheckedEndToEnd),
        ..Default::default()
    });

    // Each turn adds and completes new todo work while the goal honestly stays
    // partially_delivered. This is forward progress, not a stall, even beyond
    // MAX_GATE_ATTEMPTS milestones.
    for step in 2..=(MAX_GATE_ATTEMPTS + 3) {
        let poke = policy.decide_after_turn(&s, true).follow_up.unwrap();
        assert_eq!(poke.kind, FollowUpKind::Ownership);
        assert!(poke.message.contains("partially_delivered"));

        // Repeating or merely reordering the same completed todos must stop.
        assert!(policy.decide_after_turn(&s, true).follow_up.is_none());
        let mut reordered = s.clone();
        reordered.todos.reverse();
        assert!(
            policy
                .decide_after_turn(&reordered, true)
                .follow_up
                .is_none()
        );

        let mut next = done(&format!("phase {step}"), ConfidenceState::Verified);
        next.group = Some("graph integration".into());
        s.todos.push(next);
    }

    // Final milestone still pokes after new completed todo work.
    assert_eq!(
        kind(&policy.decide_after_turn(&s, true)),
        Some(FollowUpKind::Ownership)
    );
}

#[test]
fn delivered_goal_only_cycles_do_not_consume_future_retry_budgets() {
    let mut policy = FollowUpPolicy::new(true);
    let mut s = snapshot(vec![]);
    s.goals.push(TodoGoal::default());
    for _ in 0..=MAX_GATE_ATTEMPTS {
        s.goals[0].delivery_state = Some(DeliveryState::Undelivered);
        assert_eq!(kind(&policy.decide(&s)), Some(FollowUpKind::Ownership));
        s.goals[0].delivery_state = Some(DeliveryState::Delivered);
        assert!(policy.decide(&s).follow_up.is_none());
    }
}

#[test]
fn delivery_poke_targets_independent_goal_while_a_worker_is_running() {
    let mut active = todo("waiting", "in_progress");
    active.group = Some("worker goal".into());
    active.assigned_to = Some("worker".into());
    let mut s = snapshot(vec![active]);
    s.running_workers.push("worker".into());
    for label in ["worker goal", "parent goal"] {
        s.goals.push(TodoGoal {
            group: Some(label.into()),
            delivery_state: Some(DeliveryState::PartiallyDelivered),
            ..Default::default()
        });
    }
    let poke = FollowUpPolicy::new(true).decide(&s).follow_up.unwrap();
    assert_eq!(poke.kind, FollowUpKind::Ownership);
    assert!(poke.message.contains("parent goal"));
    assert!(!poke.message.contains("worker goal"));
}
