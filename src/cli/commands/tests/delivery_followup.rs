// Purpose: Test run-delivery follow-up prompts for empty and completed todo snapshots.
use super::*;

#[test]
fn run_delivery_continues_empty_and_completed_snapshots_without_quality_review() {
    let mut completed = test_todo("ship", "completed", "high", None, None);
    completed.group = Some("ship".into());
    for todos in [vec![], vec![completed]] {
        let mut budget = todo_followup::RunDeliveryBudget::default();
        let goals = || vec![run_delivery_goal("ship")];
        let message = crate::todo::undelivered_goal_message(&todos, &goals()).unwrap();
        assert_eq!(
            budget.follow_up(&todos, goals, true),
            Some(Err("turn_limit"))
        );
        assert_eq!(budget.follow_up(&todos, goals, false), Some(Ok(message)));
        assert_eq!(
            budget.follow_up(&todos, goals, false),
            Some(Err("unchanged_delivery"))
        );
        let mut goal = run_delivery_goal("ship");
        goal.delivery_state = Some(crate::todo::DeliveryState::Delivered);
        assert_eq!(budget.follow_up(&todos, || vec![goal], false), None);
    }
}

#[test]
fn run_delivery_defers_to_open_work_and_bounds_changing_messages() {
    let mut budget = todo_followup::RunDeliveryBudget::default();
    let open = dependency_todo("waiting", &["task"]);
    assert_eq!(
        budget.follow_up(&[open], || panic!("open work takes precedence"), false),
        None
    );
    for i in 0..todo_followup::MAX_DELIVERY_ATTEMPTS {
        assert!(matches!(
            budget.follow_up(&[], || vec![run_delivery_goal(&i.to_string())], false),
            Some(Ok(_))
        ));
    }
    assert_eq!(
        budget.follow_up(&[], || vec![run_delivery_goal("new")], false),
        Some(Err("delivery_attempt_limit"))
    );
}

#[test]
fn run_auto_poke_default_skips_quality_reviews_but_keeps_unfinished_work() {
    let mut spiked = test_todo(
        "a",
        "completed",
        "high",
        Some(ConfidenceState::Speculative),
        Some(ConfidenceState::Verified),
    );
    spiked.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];
    for todo in [spiked, test_todo("b", "completed", "high", None, None)] {
        assert!(
            build_run_auto_poke_follow_up_from_todos(
                false,
                &[todo],
                false,
                Some("stale digest".into())
            )
            .is_none()
        );
    }
    let open = test_todo("open", "pending", "high", None, None);
    assert!(matches!(
        build_run_auto_poke_follow_up_from_todos(false, &[open], false, None),
        Some(RunAutoPokeFollowUp::Incomplete { .. })
    ));
}

#[tokio::test]
async fn follow_up_stops_with_a_notice_when_todos_or_goals_are_unreadable() {
    use crate::todo::store::{TodoFile, todo_file_path};
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let session_id = "session_unreadable_todos";
    for file in [TodoFile::Todos, TodoFile::Goals] {
        let path = todo_file_path(home.path(), session_id, file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let mut state = RunFollowUps::default();
        let action = state.after_turn(session_id, None).await.unwrap();
        let (next, _, event) = follow_up_output(action, session_id, &state);
        assert!(next.is_none());
        assert_eq!(event["reason"], "unreadable_todos");
        std::fs::remove_file(path).unwrap();
    }
}

#[tokio::test]
async fn follow_up_stop_reports_session_and_reason() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let session_id = "session_auto_poke";
    crate::todo::save_todos(
        session_id,
        &[test_todo("open", "pending", "high", None, None)],
    )
    .unwrap();
    for (enabled, max_turns, reason) in [
        ("0", None, "disabled"),
        ("1", Some(1), "turn_limit"),
        ("1", None, "unchanged_todos"),
    ] {
        let _enabled = jcode_env::EnvVarGuard::set("JCODE_RUN_AUTO_POKE", enabled);
        let mut state = RunFollowUps::default();
        for turn in 1..=4 {
            let action = state.after_turn(session_id, max_turns).await.unwrap();
            let (next, notice, event) = follow_up_output(action, session_id, &state);
            assert_eq!(event["session_id"], session_id);
            if reason == "unchanged_todos" && turn < 4 {
                assert_eq!(event["message"], next.unwrap());
                assert_eq!(event["attempt"], turn);
                continue;
            }
            assert!(next.is_none());
            assert_eq!(event["type"], "auto_poke_stopped");
            assert_eq!(event["reason"], reason);
            assert_eq!(event["message"], notice.unwrap());
            break;
        }
    }
}
