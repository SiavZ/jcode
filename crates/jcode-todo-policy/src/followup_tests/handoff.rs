// Purpose: Verify digest consumption, gate exhaustion, confidence spikes, final-response latching and persisted loop state.
// Invariants: A previously sent final answer must preserve necessary work and never duplicate a completed handoff.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn weak_points_do_not_delay_completed_work() {
    let mut policy = FollowUpPolicy::new(true);
    let state = TodoSnapshot {
        todos: vec![done("ship", ConfidenceState::Verified)],
        gate_observations: [
            GateObservationKind::IntentUnderstanding,
            GateObservationKind::ClosedFeedbackLoop,
            GateObservationKind::FeedbackLoopRelevance,
            GateObservationKind::FeedbackLoopCoverage,
            GateObservationKind::FeedbackLoopTraceability,
        ]
        .into_iter()
        .map(|kind| GateObservation {
            kind,
            group: None,
            state: None,
        })
        .collect(),
        ..Default::default()
    };
    let decision = policy.decide(&state);
    assert_eq!(kind(&decision), Some(FollowUpKind::FinalResponse));
    assert!(decision.effects.clear_gate_observations);
    // Even an unacknowledged observation log cannot restart the cycle.
    assert_eq!(policy.decide(&state), Decision::default());
}

#[test]
fn empty_digest_still_consumes_the_log() {
    let mut policy = FollowUpPolicy::new(true);
    let state = TodoSnapshot {
        todos: vec![done("ship", ConfidenceState::Verified)],
        gate_observations: Vec::new(),
        ..Default::default()
    };
    // No observations: nothing to clear.
    assert!(!policy.decide(&state).effects.clear_gate_observations);
}

#[test]
fn opted_in_digest_runs_once_and_preserves_validation() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let state = TodoSnapshot {
        todos: vec![done("ship", ConfidenceState::Plausible)],
        gate_observations: vec![GateObservation {
            kind: GateObservationKind::IntentUnderstanding,
            group: None,
            state: Some("partial".into()),
        }],
        ..Default::default()
    };
    let digest = policy.decide(&state);
    assert_eq!(kind(&digest), Some(FollowUpKind::GateDigest));
    assert!(digest.effects.clear_gate_observations);
    assert!(
        digest
            .follow_up
            .unwrap()
            .message
            .starts_with(crate::TODO_GATE_DIGEST_PREFIX)
    );
    // Even an unacknowledged/repeated log must not cause another digest.
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::CompletionValidation)
    );
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![todo("new", "pending")]))),
        Some(FollowUpKind::IncompleteTodos)
    );
    assert_eq!(kind(&policy.decide(&state)), Some(FollowUpKind::GateDigest));
    assert_eq!(policy.decide(&TodoSnapshot::default()), Decision::default());
    assert_eq!(kind(&policy.decide(&state)), Some(FollowUpKind::GateDigest));
    policy.reset_cycle();
    assert_eq!(kind(&policy.decide(&state)), Some(FollowUpKind::GateDigest));
    policy.disable();
    assert_eq!(policy.decide(&state), Decision::default());
    policy.enable();
    assert_eq!(kind(&policy.decide(&state)), Some(FollowUpKind::GateDigest));
    policy.set_gate_digest_enabled(false);
    policy.reset_cycle();
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::FinalResponse)
    );
}

#[test]
fn ownership_gate_asks_once_per_distinct_gap() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let state = TodoSnapshot {
        todos: vec![done("ship", ConfidenceState::Verified)],
        goals: vec![TodoGoal {
            delivery_state: Some(DeliveryState::Undelivered),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(kind(&policy.decide(&state)), Some(FollowUpKind::Ownership));
    // Same assessment: stop instead of looping or claiming success.
    assert_eq!(policy.decide(&state), Decision::default());
}

#[test]
fn confidence_spike_is_challenged_once() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let mut spiked = done("ship", ConfidenceState::Verified);
    spiked.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];
    let state = snapshot(vec![spiked]);
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::ConfidenceSpike)
    );
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::FinalResponse)
    );
}

#[test]
fn long_session_review_precedes_poke_and_is_marked() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let state = TodoSnapshot {
        todos: vec![todo("a", "in_progress")],
        long_session_review_due: true,
        ..Default::default()
    };
    let decision = policy.decide(&state);
    assert_eq!(kind(&decision), Some(FollowUpKind::LongSessionReview));
    assert!(decision.effects.mark_long_session_review_delivered);
}

#[test]
fn exhausted_gate_budget_disarms_with_notice_and_rearms_for_new_work() {
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let mut sent = 0;
    let mut stopped = false;
    for round in 0..(MAX_GATE_ATTEMPTS as usize + 3) {
        // Keep changing wording so ownership de-dup does not stop it first,
        // while validation never passes.
        let state = snapshot(vec![done(
            &format!("ship {round}"),
            ConfidenceState::Speculative,
        )]);
        let decision = policy.decide(&state);
        if decision.follow_up.is_some() {
            sent += 1;
        }
        if decision.notice.is_some() {
            stopped = true;
            break;
        }
    }
    assert!(stopped, "breaker must trip");
    assert_eq!(sent, MAX_GATE_ATTEMPTS as usize);
    assert_eq!(
        policy.decide(&snapshot(vec![done(
            "ship x",
            ConfidenceState::Speculative
        )])),
        Decision::default()
    );
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![todo("new", "pending")]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn disable_sticks_until_enabled() {
    let mut policy = FollowUpPolicy::new(true);
    policy.disable();
    assert!(!policy.is_enabled());
    assert_skipped(
        policy.decide(&snapshot(vec![todo("a", "pending")])),
        "auto-poke is off",
    );
}

#[test]
fn snapshot_round_trips_through_json() {
    let state = TodoSnapshot {
        todos: vec![todo("a", "pending")],
        long_session_review_due: true,
        ..Default::default()
    };
    let json = serde_json::to_string(&state).unwrap();
    assert_eq!(serde_json::from_str::<TodoSnapshot>(&json).unwrap(), state);
    assert_eq!(
        serde_json::from_str::<TodoSnapshot>("{}").unwrap(),
        TodoSnapshot::default()
    );
}

#[test]
fn delivered_final_latches_completion_without_requesting_another_response() {
    let mut policy = FollowUpPolicy::new(true);
    let mut state = snapshot(vec![done("ship", ConfidenceState::Verified)]);
    state.gate_observations.push(GateObservation {
        kind: GateObservationKind::IntentUnderstanding,
        group: None,
        state: Some("partial".into()),
    });
    let decision = policy.decide_after_turn(&state, true);
    assert_eq!(decision.follow_up, None);
    assert!(decision.notice.is_none());
    assert!(decision.effects.clear_gate_observations);
    assert!(policy.final_response_requested);
    assert_eq!(
        policy.final_response_fingerprint,
        Some((state.todos.clone(), state.plan.clone(), state.goals.clone()))
    );
    // A later turn without a response or with stale observations stays quiet.
    assert_eq!(policy.decide_after_turn(&state, false), Decision::default());
    assert_eq!(policy.decide_after_turn(&state, true), Decision::default());
    assert_eq!(policy.decide(&state), Decision::default());

    // Changed completed todos start a fresh cycle and can request a response.
    state
        .todos
        .push(done("follow-up", ConfidenceState::Verified));
    assert_eq!(
        kind(&policy.decide_after_turn(&state, false)),
        Some(FollowUpKind::FinalResponse)
    );
    state.todos.push(todo("new work", "pending"));
    assert_eq!(
        kind(&policy.decide_after_turn(&state, true)),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn absent_final_response_preserves_legacy_decision() {
    let state = snapshot(vec![done("ship", ConfidenceState::Verified)]);
    let mut legacy = FollowUpPolicy::new(true);
    let mut explicit = FollowUpPolicy::new(true);
    let decision = explicit.decide_after_turn(&state, false);
    assert_eq!(kind(&decision), Some(FollowUpKind::FinalResponse));
    assert_eq!(decision, legacy.decide(&state));
    assert_eq!(explicit, legacy);
}

#[test]
fn delivered_final_does_not_bypass_work_or_quality_gates() {
    let mut review = snapshot(vec![todo("work", "pending")]);
    review.long_session_review_due = true;
    let mut ownership = snapshot(vec![done("ship", ConfidenceState::Verified)]);
    ownership.goals.push(TodoGoal {
        delivery_state: Some(DeliveryState::Undelivered),
        ..Default::default()
    });
    let mut spike = done("ship", ConfidenceState::Verified);
    spike.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];
    let mut digest = snapshot(vec![done("ship", ConfidenceState::Verified)]);
    digest.gate_observations.push(GateObservation {
        kind: GateObservationKind::IntentUnderstanding,
        group: None,
        state: Some("partial".into()),
    });
    for (state, expected) in [
        (review, FollowUpKind::LongSessionReview),
        (
            snapshot(vec![todo("work", "pending")]),
            FollowUpKind::IncompleteTodos,
        ),
        (ownership, FollowUpKind::Ownership),
        (
            snapshot(vec![done("ship", ConfidenceState::Plausible)]),
            FollowUpKind::CompletionValidation,
        ),
        (snapshot(vec![spike]), FollowUpKind::ConfidenceSpike),
        (digest, FollowUpKind::GateDigest),
    ] {
        let mut legacy = FollowUpPolicy::new(true);
        legacy.set_gate_digest_enabled(true);
        let mut delivered = legacy.clone();
        let decision = delivered.decide_after_turn(&state, true);
        assert_eq!(kind(&decision), Some(expected));
        assert_eq!(decision, legacy.decide(&state));
        assert_eq!(delivered, legacy);
        assert!(!delivered.final_response_requested);
        assert!(delivered.final_response_fingerprint.is_none());
    }
}

#[test]
fn delivered_final_preserves_gate_breaker_and_disabled_policy() {
    let state = snapshot(vec![done("ship", ConfidenceState::Speculative)]);
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    for _ in 0..MAX_GATE_ATTEMPTS {
        assert_eq!(
            kind(&policy.decide_after_turn(&state, true)),
            Some(FollowUpKind::CompletionValidation)
        );
    }
    let stopped = policy.decide_after_turn(&state, true);
    assert!(stopped.notice.is_some());
    assert!(stopped.follow_up.is_none());
    assert!(!policy.final_response_requested);
    assert!(policy.final_response_fingerprint.is_none());
    policy.disable();
    assert_eq!(policy.decide_after_turn(&state, true), Decision::default());
}

/// Field report: "Validate further: <todo>" kept firing every few seconds for
/// a todo whose goal was already marked `constraints_exhausted` with stopping
/// evidence. More turns cannot lift an exhausted constraint.
#[test]
fn documented_stop_exempts_its_todos_from_validation_nudges() {
    let mut blocked = done("ship", ConfidenceState::Plausible);
    blocked.group = Some("release".into());
    let mut other = done("docs", ConfidenceState::Plausible);
    other.group = Some("docs".into());
    let stop = |evidence: Option<&str>| crate::TodoGoal {
        group: Some("release".into()),
        iteration_maturity: Some(crate::IterationMaturity::ConstraintsExhausted),
        stopping_evidence: evidence.map(str::to_string),
        ..Default::default()
    };

    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    let mut state = snapshot(vec![blocked.clone()]);
    state.goals = vec![stop(Some(
        "staging access was revoked; cannot run the smoke test",
    ))];
    for _ in 0..(MAX_GATE_ATTEMPTS as usize + 2) {
        let decision = policy.decide(&state);
        assert_ne!(kind(&decision), Some(FollowUpKind::CompletionValidation));
        assert!(decision.notice.is_none(), "must not trip the stall breaker");
    }

    // Without evidence the stop is unsupported, so a nudge still applies.
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    state.goals = vec![stop(None)];
    assert!(policy.decide(&state).follow_up.is_some());
    assert_eq!(
        crate::todos_needing_validation(&state.todos, &state.goals).len(),
        1
    );

    // Other groups are still validated, and only they are named.
    let mut policy = FollowUpPolicy::new(true);
    policy.set_gate_digest_enabled(true);
    state.todos = vec![blocked, other];
    state.goals = vec![stop(Some("staging access was revoked"))];
    let followup = policy.decide(&state).follow_up.unwrap();
    assert_eq!(followup.kind, FollowUpKind::CompletionValidation);
    assert!(
        followup.message.contains("\"docs\""),
        "{}",
        followup.message
    );
    assert!(
        !followup.message.contains("\"ship\""),
        "{}",
        followup.message
    );
}

#[test]
fn incomplete_budget_accepts_legacy_todo_item_fingerprint() {
    let legacy = r#"{"fingerprint":[{"content":"x","status":"pending","priority":"high","id":"a"}],"attempts":2}"#;
    let budget: IncompleteTodoBudget = serde_json::from_str(legacy).expect("legacy budget");
    assert_eq!(budget.attempts_used(), 2);
}
