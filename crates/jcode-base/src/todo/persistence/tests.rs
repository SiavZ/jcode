// Purpose: Round-trip plans and observations and verify long-session review delivery and log bounds.
// Invariants: Age the private review clock without exposing its threshold in the reminder and deliver the review once.
// Outbound module/file tree:
// crates/jcode-base/src/todo/persistence/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── external: chrono [test]
// └── external: tempfile [test]
use super::super::snapshot::load_plan;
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
fn gate_observations_round_trip_and_clear() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let session = "gate-observation-round-trip";
    assert!(
        load_gate_observations(session)
            .expect("load empty")
            .is_empty()
    );
    append_gate_observations(
        session,
        &[intent_observation(Some(IntentUnderstanding::Partial))],
    )
    .expect("append");
    append_gate_observations(
        session,
        &[loop_observation(
            Some("perf"),
            Some(FeedbackLoopState::Strong),
        )],
    )
    .expect("append");
    let stored = load_gate_observations(session).expect("load");
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].kind, GateObservationKind::IntentUnderstanding);
    assert_eq!(stored[1].group.as_deref(), Some("perf"));

    clear_gate_observations(session).expect("clear");
    assert!(load_gate_observations(session).expect("reload").is_empty());
    // Clearing an absent log is not an error, since the digest path clears
    // unconditionally.
    clear_gate_observations(session).expect("clear again");

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// A very long turn must not grow the log without bound. Repeats collapse in
/// the digest anyway, so dropping the oldest costs nothing it would report.
#[test]
fn gate_observation_log_is_capped() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let session = "gate-observation-cap";
    let batch: Vec<GateObservation> = (0..MAX_GATE_OBSERVATIONS + 50)
        .map(|_| intent_observation(Some(IntentUnderstanding::Partial)))
        .collect();
    append_gate_observations(session, &batch).expect("append");
    assert_eq!(
        load_gate_observations(session).expect("load").len(),
        MAX_GATE_OBSERVATIONS
    );

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

fn todo(content: &str, status: &str, group: Option<&str>) -> TodoItem {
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

#[test]
fn long_session_review_is_private_durable_and_one_shot() {
    let _guard = storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = "long-review-one-shot";
    let todos = vec![todo("work", "in_progress", Some("ship"))];

    update_todo_review_cycle(session, &[], &todos).expect("start cycle");
    assert!(!take_long_session_review_if_due(session).expect("fresh cycle"));

    let path = todo_review_path(session).expect("review path");
    storage::write_json_fast(
        &path,
        &TodoReviewState {
            cycle_started_at: chrono::Utc::now()
                - TODO_LONG_SESSION_REVIEW_AFTER
                - chrono::Duration::seconds(1),
            review_delivered: false,
        },
    )
    .expect("age cycle");
    assert!(take_long_session_review_if_due(session).expect("due review"));
    assert!(!take_long_session_review_if_due(session).expect("one shot"));
    assert!(!TODO_LONG_SESSION_REVIEW_MESSAGE.contains("30"));
    assert!(
        !TODO_LONG_SESSION_REVIEW_MESSAGE
            .to_ascii_lowercase()
            .contains("threshold")
    );
    assert!(is_auto_poke_message(TODO_LONG_SESSION_REVIEW_MESSAGE));

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[test]
fn plan_intent_fields_round_trip_through_storage() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let plan = TodoPlan {
        user_intention: Some("Preserve why the user requested the work".to_string()),
        understands_user_intent: Some(IntentUnderstanding::Clear),
        ..Default::default()
    };
    save_plan("user-intention-round-trip", &plan).expect("save plan");
    let stored =
        std::fs::read_to_string(plan_path("user-intention-round-trip").expect("plan path"))
            .expect("read stored plan");
    assert!(stored.contains("\"understands_user_intent\""));
    assert!(!stored.contains("\"alignment_score\""));
    assert!(!stored.contains("\"user_intention_alignment\""));

    let loaded = load_plan("user-intention-round-trip").expect("load plan");
    assert_eq!(loaded, plan);

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}
