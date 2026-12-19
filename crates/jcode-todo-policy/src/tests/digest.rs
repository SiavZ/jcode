// Purpose: Check repeated observations, group separation, late improvements and acceptance coverage in digests.
// Invariants: An empty observation list stays silent. Persisted digest text still classifies as synthetic.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/tests/digest.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// └── crates/jcode-todo-policy/src/quality.rs
use super::*;

fn intent_observation(state: Option<IntentUnderstanding>) -> GateObservation {
    GateObservation {
        kind: GateObservationKind::IntentUnderstanding,
        group: None,
        state: state.map(|state| state.as_str().to_string()),
    }
}

fn loop_observation(group: Option<&str>, state: Option<FeedbackLoopState>) -> GateObservation {
    GateObservation {
        kind: GateObservationKind::ClosedFeedbackLoop,
        group: group.map(str::to_string),
        state: state.map(|state| state.as_str().to_string()),
    }
}

#[test]
fn substitute_and_blocked_checks_do_not_pass_involved_acceptance_gate() {
    let goal = |relevance| TodoGoal {
        difficulty: Some(Difficulty::Involved),
        feedback_loop_relevance: Some(relevance),
        ..Default::default()
    };

    assert!(!feedback_loop_relevance_passes(&goal(
        FeedbackLoopRelevance::Synthetic
    )));
    assert!(!feedback_loop_relevance_passes(&goal(
        FeedbackLoopRelevance::Representative
    )));
    assert!(!feedback_loop_relevance_passes(&goal(
        FeedbackLoopRelevance::AcceptanceBlocked
    )));
    assert!(feedback_loop_relevance_passes(&goal(
        FeedbackLoopRelevance::AcceptanceAligned
    )));
}

/// A score that climbed only after work was underway still gets raised, and
/// is described as the coverage gap it is. Suppressing it would let an agent
/// clear the gate by writing a good assessment at the end, after the work it
/// was supposed to govern was already done and booked.
#[test]
fn digest_still_raises_a_point_whose_score_climbed_late() {
    let observations = vec![
        intent_observation(Some(IntentUnderstanding::Uncertain)),
        intent_observation(Some(IntentUnderstanding::Partial)),
        intent_observation(Some(IntentUnderstanding::Partial)),
    ];
    let climbed = TodoPlan {
        understands_user_intent: Some(IntentUnderstanding::Clear),
        understands_user_intent_history: vec![
            IntentUnderstanding::Uncertain,
            IntentUnderstanding::Partial,
            IntentUnderstanding::Clear,
        ],
        ..Default::default()
    };
    let digest = build_gate_digest(&observations, &climbed, &[])
        .expect("a late climb must still be raised, not silently dropped");
    assert_eq!(digest.matches("\n- ").count(), 1);
    // Worded as "you started without understanding", not "you never
    // understood": the latter would contradict the passing final state and
    // invite the model to argue with the reminder instead of acting on it.
    assert!(digest.contains("started this work without understanding"));
    assert!(digest.contains("(flagged 3 times this turn)"));
    assert!(!digest.contains("never became solid"));
}

/// The late-climb wording is per point, so one turn can carry both a goal
/// that closed its loop late and a goal that never closed one at all.
#[test]
fn digest_words_late_climbs_and_never_closed_goals_differently() {
    let observations = vec![
        loop_observation(Some("closed late"), Some(FeedbackLoopState::Usable)),
        loop_observation(Some("never closed"), Some(FeedbackLoopState::Usable)),
    ];
    let goals = vec![
        TodoGoal {
            group: Some("closed late".to_string()),
            closed_feedback_loop: Some(FeedbackLoopState::Closed),
            ..Default::default()
        },
        TodoGoal {
            group: Some("never closed".to_string()),
            closed_feedback_loop: Some(FeedbackLoopState::Usable),
            ..Default::default()
        },
    ];
    let digest = build_gate_digest(&observations, &TodoPlan::default(), &goals)
        .expect("both goals should be surfaced");
    assert_eq!(digest.matches("\n- ").count(), 2);
    assert!(digest.contains(
        "the goal for \"closed late\" was worked on before its feedback loop was closed"
    ));
    assert!(digest.contains("the goal for \"never closed\" never closed its feedback loop"));
}

#[test]
fn digest_directs_weak_relevance_and_coverage_to_real_failure_surfaces() {
    let observations = vec![
        GateObservation {
            kind: GateObservationKind::FeedbackLoopRelevance,
            group: Some("release".to_string()),
            state: Some("indirect".to_string()),
        },
        GateObservation {
            kind: GateObservationKind::FeedbackLoopCoverage,
            group: Some("release".to_string()),
            state: Some("narrow".to_string()),
        },
    ];
    let digest = build_gate_digest(&observations, &TodoPlan::default(), &[])
        .expect("weak feedback-loop dimensions should be surfaced");

    for guidance in [
        "public interfaces",
        "integration boundaries",
        "custom harness",
        "externally blocked",
        "main workflows",
        "edge cases",
        "packaging",
        "likely failure modes",
    ] {
        assert!(
            digest.contains(guidance),
            "digest omitted {guidance}: {digest}"
        );
    }
    assert!(!digest.to_ascii_lowercase().contains("threshold"));
    assert!(!digest.contains("representative+main_paths"));
}

#[test]
fn digest_reports_a_point_that_never_resolved() {
    let observations = vec![intent_observation(Some(IntentUnderstanding::Partial))];
    let unresolved = TodoPlan {
        understands_user_intent: Some(IntentUnderstanding::Partial),
        understands_user_intent_history: vec![IntentUnderstanding::Partial],
        ..Default::default()
    };
    let digest = build_gate_digest(&observations, &unresolved, &[])
        .expect("an unresolved point should be surfaced");
    assert!(digest.starts_with(TODO_GATE_DIGEST_PREFIX));
    assert!(digest.contains("what the user actually wants"));
    // Framed as verification, since by turn end the work is already done.
    assert!(digest.contains("double-check"));
    // Private calibration stays private.
    assert!(!digest.to_ascii_lowercase().contains("threshold"));
}

/// A long iterative turn flags the same point on every write. The digest
/// must collapse those into one line, not a wall of duplicates.
#[test]
fn digest_collapses_repeats_and_counts_them() {
    let observations: Vec<GateObservation> = (0..9)
        .map(|_| loop_observation(Some("utf16 transcode"), Some(FeedbackLoopState::Strong)))
        .collect();
    let goals = vec![TodoGoal {
        group: Some("utf16 transcode".to_string()),
        closed_feedback_loop: Some(FeedbackLoopState::Strong),
        ..Default::default()
    }];
    let digest = build_gate_digest(&observations, &TodoPlan::default(), &goals)
        .expect("an unresolved goal should be surfaced");
    assert_eq!(
        digest.matches("\n- ").count(),
        1,
        "nine identical flags should collapse to one line: {digest}"
    );
    assert!(digest.contains("flagged 9 times"));
    assert!(digest.contains("utf16 transcode"));
}

/// Each goal gets its own line, named by group, so a multi-goal turn does
/// not blur two different problems into one instruction.
#[test]
fn digest_separates_goals_by_group() {
    let observations = vec![
        loop_observation(Some("transcode"), Some(FeedbackLoopState::Usable)),
        loop_observation(Some("render"), Some(FeedbackLoopState::Usable)),
        loop_observation(Some("render"), Some(FeedbackLoopState::Usable)),
    ];
    let goals = vec![
        TodoGoal {
            group: Some("transcode".to_string()),
            closed_feedback_loop: Some(FeedbackLoopState::Usable),
            ..Default::default()
        },
        TodoGoal {
            group: Some("render".to_string()),
            closed_feedback_loop: Some(FeedbackLoopState::Usable),
            ..Default::default()
        },
    ];
    let digest = build_gate_digest(&observations, &TodoPlan::default(), &goals)
        .expect("both goals should be surfaced");
    assert_eq!(digest.matches("\n- ").count(), 2);
    assert!(digest.contains("transcode"));
    assert!(digest.contains("render"));
    // The repeated goal is collapsed and counted, the single one is not.
    assert!(digest.contains("(flagged 2 times this turn)"));
}

/// An ungrouped goal has no label to name, so the line must still read
/// cleanly rather than rendering an empty quoted string.
#[test]
fn digest_handles_the_ungrouped_goal() {
    let digest = build_gate_digest(
        &[loop_observation(None, Some(FeedbackLoopState::Absent))],
        &TodoPlan::default(),
        &[TodoGoal {
            closed_feedback_loop: Some(FeedbackLoopState::Absent),
            ..Default::default()
        }],
    )
    .expect("ungrouped goal should be surfaced");
    assert!(!digest.contains("\"\""));
    assert!(digest.contains("the goal never closed its feedback loop"));
}

#[test]
fn digest_is_empty_without_observations() {
    assert_eq!(build_gate_digest(&[], &TodoPlan::default(), &[]), None);
}

/// The digest is persisted as a user-role message so the model treats it as
/// a continuation, so reload must not re-render it as a user prompt.
#[test]
fn digest_is_recognized_as_a_synthetic_message() {
    let digest = build_gate_digest(
        &[intent_observation(Some(IntentUnderstanding::Partial))],
        &TodoPlan::default(),
        &[],
    )
    .expect("digest");
    assert!(is_auto_poke_message(&digest));
}
