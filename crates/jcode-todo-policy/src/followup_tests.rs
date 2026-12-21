// Purpose: Exercise auth and goal blockers, running tasks, mixed actionable work and retry resets.
// Invariants: Blocked-only snapshots must preserve retries while independent work can still proceed. Supply shared snapshots to child cases.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// └── crates/jcode-todo-policy/src/followup_tests/handoff.rs
use super::*;
use crate::{
    ConfidenceState, DeliveryState, GateObservation, GateObservationKind, IntentUnderstanding,
    is_auto_poke_message,
};

fn todo(content: &str, status: &str) -> TodoItem {
    TodoItem {
        content: content.into(),
        status: status.into(),
        priority: "high".into(),
        id: content.into(),
        ..Default::default()
    }
}

fn done(content: &str, confidence: ConfidenceState) -> TodoItem {
    TodoItem {
        completion_confidence: Some(confidence),
        ..todo(content, "completed")
    }
}

fn snapshot(todos: Vec<TodoItem>) -> TodoSnapshot {
    TodoSnapshot {
        todos,
        ..Default::default()
    }
}

fn kind(decision: &Decision) -> Option<FollowUpKind> {
    decision.follow_up.as_ref().map(|f| f.kind)
}

#[test]
fn related_directions_only_continue_as_real_pending_todos() {
    let mut state = snapshot(vec![
        todo("Ship", "completed"),
        todo("Check readback", "pending"),
    ]);
    state.plan.future_work = vec![
        crate::FutureDirection {
            name: "Check readback".into(),
            relevance: crate::IntentRelevance::Related,
            promoted_in: Some(1),
        },
        crate::FutureDirection {
            name: "Old suggestion".into(),
            relevance: crate::IntentRelevance::Related,
            promoted_in: None,
        },
    ];
    let mut legacy = serde_json::json!(FollowUpPolicy::new(true));
    legacy["related_review"] = serde_json::json!({"anchor":"Ship", "rounds":1, "seen":[]});
    let mut policy: FollowUpPolicy = serde_json::from_value(legacy).unwrap();
    assert!(
        !serde_json::json!(policy)
            .as_object()
            .unwrap()
            .contains_key("related_review")
    );
    let poke = policy.decide_after_turn(&state, true).follow_up.unwrap();
    assert_eq!(poke.kind, FollowUpKind::IncompleteTodos);
    assert!(poke.message.contains("Check readback"));
    assert!(!poke.message.contains("Old suggestion"));
    state.todos[1].status = "completed".into();
    assert!(policy.decide_after_turn(&state, true).follow_up.is_none());
    assert_eq!(
        kind(&FollowUpPolicy::new(true).decide(&state)),
        Some(FollowUpKind::FinalResponse)
    );
}

#[test]
fn original_related_review_remains_a_synthetic_reminder() {
    let old = crate::messages::wrap_auto_poke_reminder(
        "Review these related directions against the original user request. Use the todo tool's add field for unfinished, authorized actions that directly advance it. Keep their names and continue the work. Skip duplicates, optional extras and new scope.\n- [related] \"Check readback\"",
    );
    assert_eq!(
        crate::auto_poke_display_summary(&old),
        Some(crate::directions::REVIEW_NOTICE)
    );
}

fn assert_skipped(decision: Decision, reason: &str) {
    assert!(decision.follow_up.is_none());
    assert!(
        decision.notice.as_deref().unwrap().contains(reason),
        "{decision:?}"
    );
}

#[test]
fn completely_blocked_pauses_retries_but_not_independent_work() {
    let mut blocked = todo("no-way-forward", "pending");
    blocked.requires_user_auth = Some(crate::TodoUserAuth {
        reason: "Required data is permanently unavailable".into(),
    });
    assert!(todo_requires_user_auth(&blocked));
    let mut state = snapshot(vec![blocked]);
    state.long_session_review_due = true;
    let mut policy = FollowUpPolicy::new(true);
    for _ in 0..10 {
        assert_skipped(policy.decide(&state), "permanently unavailable");
    }
    state.long_session_review_due = false;
    state.todos.push(todo("independent", "pending"));
    let followup = policy.decide(&state).follow_up.unwrap();
    assert!(followup.message.contains("independent"));
    assert!(!followup.message.contains("no-way-forward"));
    state.todos.pop();
    state.todos[0].requires_user_auth = None;
    assert_eq!(
        kind(&policy.decide(&state)),
        Some(FollowUpKind::IncompleteTodos)
    );
    for status in ["completed", "cancelled", "done"] {
        state.todos[0].status = status.into();
        state.todos[0].requires_user_auth = Some(crate::TodoUserAuth::default());
        assert!(!todo_requires_user_auth(&state.todos[0]));
    }
}

#[test]
fn user_auth_ignores_invalid_programmatic_snapshots() {
    for reason in ["", " \n\t"] {
        let mut item = todo("still actionable", "pending");
        item.requires_user_auth = Some(crate::TodoUserAuth {
            reason: reason.into(),
        });
        assert!(!todo_requires_user_auth(&item));
        let mut policy = FollowUpPolicy::new(true);
        let decision = policy.decide(&snapshot(vec![item]));
        assert_eq!(kind(&decision), Some(FollowUpKind::IncompleteTodos));
    }
    let mut valid = todo("owner approval", "pending");
    valid.requires_user_auth = Some(crate::TodoUserAuth {
        reason: " Required data is permanently unavailable ".into(),
    });
    assert!(todo_requires_user_auth(&valid));
    valid.status = "completed".into();
    assert!(!todo_requires_user_auth(&valid));
}

#[test]
fn removed_user_action_condition_does_not_pause_work() {
    let item: TodoItem = serde_json::from_value(serde_json::json!({
        "id": "old", "content": "Continue work", "status": "pending", "priority": "high",
        "requires_user_action": {"action": "Choose an option", "reason": "Preference"}
    }))
    .unwrap();
    assert!(item.requires_user_auth.is_none());
    let mut policy = FollowUpPolicy::new(true);
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![item]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn user_auth_serialization_rejects_missing_or_blank_fields() {
    let legacy =
        serde_json::json!({"id":"a", "content":"A", "status":"pending", "priority":"high"});
    assert!(
        serde_json::from_value::<TodoItem>(legacy.clone())
            .unwrap()
            .requires_user_auth
            .is_none()
    );
    for required in [
        serde_json::json!({"reason":""}),
        serde_json::json!({"reason":" \n\t"}),
        serde_json::json!({}),
    ] {
        let mut value = legacy.clone();
        value["requires_user_auth"] = required;
        assert!(serde_json::from_value::<TodoItem>(value).is_err());
    }
    let mut value = legacy;
    value["requires_user_auth"] = serde_json::json!({"reason":"No implementation exists"});
    let item: TodoItem = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(item).unwrap()["requires_user_auth"],
        value["requires_user_auth"]
    );
}

#[test]
fn goal_that_cannot_complete_stops_only_its_own_todos_without_spending_budget() {
    let mut abandoned = todo("migrate data", "pending");
    abandoned.group = Some("migration".into());
    let mut state = snapshot(vec![abandoned.clone()]);
    state.goals = vec![TodoGoal {
        group: Some(" migration ".into()),
        cannot_complete: Some("Source data was deleted upstream".into()),
        ..Default::default()
    }];
    state.long_session_review_due = true;
    let mut policy = FollowUpPolicy::new(true);
    for _ in 0..10 {
        assert_skipped(policy.decide(&state), "deleted upstream");
    }
    assert!(is_incomplete_todo(&abandoned));
    assert!(todo_goal_cannot_complete(&abandoned, &state.goals));
    assert_eq!(
        todo_cannot_complete_reason(&abandoned, &state.goals),
        Some("Source data was deleted upstream")
    );
    state.long_session_review_due = false;
    // Ungrouped work belongs to a different goal and stays actionable.
    state.todos.push(todo("independent", "pending"));
    assert!(!todo_goal_cannot_complete(&state.todos[1], &state.goals));
    let followup = policy.decide(&state).follow_up.unwrap();
    assert!(followup.message.contains("independent"));
    assert!(!followup.message.contains("migrate data"));
    state.todos.pop();
    // A blank reason is not a declaration, and clearing it resumes the work.
    for cleared in [Some(" \n".to_string()), None] {
        state.goals[0].cannot_complete = cleared;
        assert!(!todo_goal_cannot_complete(&state.todos[0], &state.goals));
    }
    let followup = policy.decide(&state).follow_up.unwrap();
    assert_eq!(followup.kind, FollowUpKind::IncompleteTodos);
    assert!(followup.message.contains("migrate data"));
    assert_eq!(state.todos[0].status, "pending");
}

#[test]
fn removed_item_blockers_never_pause_work() {
    // Old sessions stored item-level blockers. They load as ordinary
    // actionable todos instead of failing or staying silently suppressed.
    let loaded: TodoItem = serde_json::from_value(serde_json::json!({
        "id":"a", "content":"A", "status":"pending", "priority":"high",
        "external_blocker": {"reason":"wait", "review_at":"2099-01-01T00:00:00Z"},
        "completely_blocked": {"reason":"No way forward"}
    }))
    .unwrap();
    assert!(loaded.requires_user_auth.is_none());
    let mut policy = FollowUpPolicy::new(true);
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![loaded]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn running_dependencies_pause_without_consuming_budget_or_reviews() {
    let mut policy = FollowUpPolicy::new(true);
    let mut state = snapshot(vec![TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["build".into()],
        ..todo("validate", "in_progress")
    }]);
    // First exhaust the actionable budget, then explicitly wait. Resolution
    // must get a fresh budget even though the todo payload did not change.
    for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert_eq!(
            kind(&policy.decide(&state)),
            Some(FollowUpKind::IncompleteTodos)
        );
    }
    assert_skipped(
        policy.decide(&state),
        &format!("{} automatic retries", INCOMPLETE_TODO_MAX_ATTEMPTS),
    );
    state.running_background_tasks = vec!["build".into()];
    state.long_session_review_due = true;
    for _ in 0..10 {
        assert_skipped(policy.decide(&state), "running task build");
    }
    state.running_background_tasks.clear();
    state.long_session_review_due = false;
    for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert_eq!(
            kind(&policy.decide(&state)),
            Some(FollowUpKind::IncompleteTodos)
        );
    }
}

#[test]
fn mixed_dependencies_poke_only_actionable_todos() {
    let mut policy = FollowUpPolicy::new(true);
    let mut state = snapshot(vec![
        TodoItem {
            requires_user_auth: None,
            waiting_reason: None,
            waiting_on: vec!["build".into()],
            ..todo("blocked-validation", "pending")
        },
        todo("write-tests", "in_progress"),
    ]);
    state.running_background_tasks = vec!["build".into()];
    let decision = policy.decide(&state);
    let follow_up = decision
        .follow_up
        .expect("independent work should continue");
    assert_eq!(follow_up.kind, FollowUpKind::IncompleteTodos);
    assert!(
        crate::unwrap_auto_poke_reminder(&follow_up.message)
            .starts_with("You have 1 incomplete todo.")
    );
    assert!(follow_up.message.contains("write-tests"));
    assert!(!follow_up.message.contains("blocked-validation"));
    assert!(is_auto_poke_message(&follow_up.message));
}

#[test]
fn dependencies_only_block_when_runtime_confirms_running() {
    let todo = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["first".into(), "second".into()],
        ..todo("work", "pending")
    };
    assert!(!todo_waits_on_running_task(&todo, |_| false));
    assert!(todo_waits_on_running_task(&todo, |id| id == "second"));
    assert!(!todo_waits_on_running_task(&todo, |id| id == "unrelated"));
    let mut policy = FollowUpPolicy::new(true);
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![todo]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn disabled_policy_never_follows_up() {
    let mut policy = FollowUpPolicy::new(false);
    assert_skipped(
        policy.decide(&snapshot(vec![todo("a", "pending")])),
        "auto-poke is off",
    );
    policy.enable();
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![todo("a", "pending")]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[test]
fn pokes_count_down_the_budget_per_distinct_state() {
    let mut policy = FollowUpPolicy::new(true);
    let open = snapshot(vec![todo("a", "pending"), todo("b", "in_progress")]);
    let first = policy.decide(&open);
    let follow_up = first.follow_up.expect("poke");
    assert_eq!(follow_up.kind, FollowUpKind::IncompleteTodos);
    assert!(is_auto_poke_message(&follow_up.message));
    assert!(follow_up.notice.contains("2 incomplete todos"));
    assert!(follow_up.notice.contains(&format!(
        "1/{}: {} left",
        INCOMPLETE_TODO_MAX_ATTEMPTS,
        INCOMPLETE_TODO_MAX_ATTEMPTS - 1
    )));
    for attempt in 2..=INCOMPLETE_TODO_MAX_ATTEMPTS {
        let next = policy.decide(&open).follow_up.unwrap();
        assert_eq!(next.kind, FollowUpKind::IncompleteTodos);
        assert!(next.notice.contains(&format!(
            "{attempt}/{}: {} left",
            INCOMPLETE_TODO_MAX_ATTEMPTS,
            INCOMPLETE_TODO_MAX_ATTEMPTS - attempt
        )));
    }
    // Unchanged work exhausts the configured budget without disabling it.
    assert_skipped(
        policy.decide(&open),
        &format!("{} automatic retries", INCOMPLETE_TODO_MAX_ATTEMPTS),
    );
    assert_skipped(
        policy.decide(&open),
        &format!("{} automatic retries", INCOMPLETE_TODO_MAX_ATTEMPTS),
    );
    assert!(policy.is_enabled());
    // Progress re-arms the poke.
    let progressed = snapshot(vec![todo("a", "completed"), todo("b", "in_progress")]);
    assert!(
        policy
            .decide(&progressed)
            .follow_up
            .unwrap()
            .notice
            .contains(&format!(
                "1/{}: {} left",
                INCOMPLETE_TODO_MAX_ATTEMPTS,
                INCOMPLETE_TODO_MAX_ATTEMPTS - 1
            ))
    );
}

#[test]
fn incomplete_budget_resets_after_clear_and_explicit_cycle_reset() {
    let open = snapshot(vec![todo("a", "pending")]);
    let mut policy = FollowUpPolicy::new(true);
    for clear in [
        TodoSnapshot::default(),
        snapshot(vec![done("a", ConfidenceState::Verified)]),
    ] {
        for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
            assert_eq!(
                kind(&policy.decide(&open)),
                Some(FollowUpKind::IncompleteTodos)
            );
        }
        assert_skipped(
            policy.decide(&open),
            &format!("{} automatic retries", INCOMPLETE_TODO_MAX_ATTEMPTS),
        );
        policy.decide(&clear);
    }
    for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert_eq!(
            kind(&policy.decide(&open)),
            Some(FollowUpKind::IncompleteTodos)
        );
    }
    assert_skipped(
        policy.decide(&open),
        &format!("{} automatic retries", INCOMPLETE_TODO_MAX_ATTEMPTS),
    );
    policy.reset_cycle();
    assert_eq!(
        kind(&policy.decide(&open)),
        Some(FollowUpKind::IncompleteTodos)
    );
    policy.disable();
    policy.reset_cycle();
    assert_skipped(policy.decide(&open), "auto-poke is off");
    let changed = snapshot(vec![todo("changed", "pending")]);
    assert_skipped(policy.decide(&changed), "auto-poke is off");
}

#[test]
fn incomplete_budget_tracks_open_item_state_not_just_count() {
    let mut budget = IncompleteTodoBudget::default();
    let mut todos = vec![todo("a", "pending"), done("b", ConfidenceState::Verified)];
    for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert!(budget.allow_follow_up(&todos));
    }
    assert!(!budget.allow_follow_up(&todos));
    // Unrelated completed-item wording does not buy more retries.
    todos[1].content = "new completed wording".into();
    assert!(!budget.allow_follow_up(&todos));
    todos[0].status = "in_progress".into();
    for _ in 0..INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert!(budget.allow_follow_up(&todos));
    }
    assert!(!budget.allow_follow_up(&todos));
    todos[0].status = "cancelled".into();
    assert!(budget.allow_follow_up(&todos));
    todos[0].status = "in_progress".into();
    assert!(budget.allow_follow_up(&todos));
}

#[test]
fn no_todos_stays_armed_and_quiet() {
    let mut policy = FollowUpPolicy::new(true);
    assert_eq!(policy.decide(&TodoSnapshot::default()), Decision::default());
    assert!(policy.is_enabled());
    assert_eq!(
        kind(&policy.decide(&snapshot(vec![todo("a", "pending")]))),
        Some(FollowUpKind::IncompleteTodos)
    );
}

#[path = "followup_tests/delivery.rs"]
mod delivery;
#[path = "followup_tests/handoff.rs"]
mod handoff;
