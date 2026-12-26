// Purpose: Check waits on background tasks and todos blocked on user sign-in.
// Invariants: Unknown, stale and cancelled tasks never wait forever.
// Outbound module/file tree:
// src/cli/commands/tests/run_dependencies.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── external: uuid [test]
// ├── src/cli/commands/tests/run_dependencies_ended.rs
// └── src/cli/commands_tests.rs
use super::*;

/// How long a wait must go on. The tests also read what it did meanwhile, so a
/// busy machine needs the time.
const STILL_WAITING: std::time::Duration = std::time::Duration::from_secs(1);

/// The look of a run that has turned no wake off before.
async fn prepare_run_todo_follow_up(
    manager: &crate::background::BackgroundTaskManager,
    session_id: &str,
    todos: &[crate::todo::TodoItem],
    may_resume: bool,
) -> (Vec<crate::todo::TodoItem>, Option<String>) {
    let mut owed = Default::default();
    super::prepare_run_todo_follow_up(manager, session_id, todos, may_resume, &mut owed).await
}

#[tokio::test]
async fn user_auth_cli_pauses_only_that_todo_and_keeps_peers_actionable() {
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
    let mut blocked = dependency_todo("blocked", &[]);
    blocked.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Required source data no longer exists".into(),
    });
    let (actionable, resumed) =
        prepare_run_todo_follow_up(&manager, "owner", &[blocked.clone()], true).await;
    assert!(actionable.is_empty());
    assert!(resumed.is_none());
    let notice = run_blocked_notice(&[blocked.clone()], &[]).unwrap();
    assert_eq!(
        notice,
        "✋ Needs your login.\nblocked: Required source data no longer exists"
    );

    let independent = dependency_todo("independent", &[]);
    let all = vec![blocked.clone(), independent];
    let (actionable, _) = prepare_run_todo_follow_up(&manager, "owner", &all, true).await;
    assert_eq!(actionable.len(), 1);
    assert_eq!(actionable[0].id, "independent");
    let poke = run_actionable_poke_message("original".into(), &all, &actionable);
    assert!(poke.contains("independent"));
    assert!(!poke.contains("Required source data"));

    blocked.requires_user_auth = None;
    let (actionable, _) =
        prepare_run_todo_follow_up(&manager, "owner", &[blocked.clone()], true).await;
    assert_eq!(actionable.len(), 1);
    assert_eq!(actionable[0].status, "pending");
    assert!(run_user_auth_notice(&[blocked]).is_none());
}

#[test]
fn cli_notice_reports_user_auth_and_goal_that_cannot_complete() {
    let mut blocked = dependency_todo("blocked", &[]);
    blocked.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Log in to the deploy dashboard".into(),
    });
    let mut abandoned = dependency_todo("service", &[]);
    abandoned.group = Some("migration".into());
    let goals = vec![crate::todo::TodoGoal {
        group: Some("migration".into()),
        cannot_complete: Some("Source data was deleted upstream".into()),
        ..Default::default()
    }];
    // The declared goal covers only its own group's todos.
    assert!(run_cannot_complete_notice(&[blocked.clone()], &goals).is_none());
    let notice = run_blocked_notice(&[blocked.clone(), abandoned.clone()], &goals).unwrap();
    assert!(notice.contains("Needs your login."));
    assert!(notice.contains("Goal cannot be completed."));
    assert!(notice.contains("Source data was deleted upstream"));
    for status in ["completed", "cancelled"] {
        blocked.status = status.into();
        abandoned.status = status.into();
        assert!(run_blocked_notice(&[blocked.clone(), abandoned.clone()], &goals).is_none());
        assert_eq!(
            run_actionable_todos(&[blocked.clone()], &[], "owner").len(),
            1
        );
    }
}

#[tokio::test]
async fn run_await_dependency_waits_without_poking_and_resumes_on_terminal_or_timeout() {
    let _guard = crate::storage::lock_test_env();
    for timed_out in [false, true] {
        let key = format!("cli-await-{}", uuid::Uuid::new_v4());
        let id = crate::todo::await_dependency::dependency_id(&key, 1);
        let path = crate::storage::runtime_dir()
            .join(crate::todo::await_dependency::STATE_DIR)
            .join(format!("{key}.json"));
        let mut state = serde_json::json!({
            "key": key, "session_id": "cli-await", "swarm_id": "swarm",
            "target_status": ["completed"], "requested_ids": ["worker"],
            "created_at_unix_ms": 1, "deadline_unix_ms": u64::MAX,
            "background": true, "notify": true, "wake": true, "final_response": null
        });
        crate::storage::write_json_fast(&path, &state).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
        let todos = vec![dependency_todo("waiting", &[&id])];
        let mut mixed = todos.clone();
        mixed.push(dependency_todo("independent", &[]));
        let (actionable, _) = prepare_run_todo_follow_up(&manager, "cli-await", &mixed, true).await;
        assert_eq!(actionable.len(), 1);
        assert_eq!(actionable[0].id, "independent");
        assert_eq!(run_actionable_todos(&todos, &[], "foreign").len(), 1);
        let mut followup = std::pin::pin!(prepare_run_todo_follow_up(
            &manager,
            "cli-await",
            &todos,
            true
        ));
        assert!(
            tokio::time::timeout(STILL_WAITING, &mut followup)
                .await
                .is_err()
        );
        let saved: serde_json::Value = crate::storage::read_json(&path).unwrap();
        assert_eq!(
            saved["wake"], false,
            "CLI owns the continuation, not a second daemon turn"
        );
        if timed_out {
            state["deadline_unix_ms"] = 0.into();
        } else {
            state["final_response"] =
                serde_json::json!({"completed":true,"summary":"worker finished"});
        }
        crate::storage::write_json_fast(&path, &state).unwrap();
        let (actionable, resumed) =
            tokio::time::timeout(std::time::Duration::from_secs(30), &mut followup)
                .await
                .unwrap();
        assert_eq!(actionable.len(), 1);
        assert!(resumed.unwrap().contains(&id));
        std::fs::remove_file(path).unwrap();
    }
}

#[tokio::test]
async fn run_dependency_mixed_work_stays_actionable_and_scoped() {
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
    let (finish, wait) = tokio::sync::oneshot::channel();
    let task = manager
        .spawn("test", "cli-owned", |_| async move {
            let _ = wait.await;
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    let todos = vec![
        dependency_todo("waiting", &[&task.task_id]),
        dependency_todo("independent", &[]),
    ];
    let (actionable, resumed) =
        prepare_run_todo_follow_up(&manager, "cli-owned", &todos, true).await;
    assert!(resumed.is_none());
    assert_eq!(actionable.len(), 1);
    assert_eq!(actionable[0].id, "independent");
    let followup = build_run_auto_poke_follow_up_from_todos(true, &actionable, false, None);
    let Some(RunAutoPokeFollowUp::Incomplete { count, message }) = followup else {
        panic!("independent work must remain actionable");
    };
    assert_eq!(count, 1);
    let message = run_actionable_poke_message(message, &todos, &actionable);
    assert!(message.contains("Actionable todos:\n- \"todo independent\""));
    assert!(
        !message.contains("\"todo waiting\""),
        "blocked work is not actionable"
    );
    assert!(crate::todo::is_auto_poke_message(&message));
    let mut completed = dependency_todo("completed", &[&task.task_id]);
    completed.status = "completed".to_string();
    let (finished, _) = prepare_run_todo_follow_up(&manager, "cli-owned", &[completed], true).await;
    assert_eq!(
        finished.len(),
        1,
        "finished todos must retain completion validation"
    );
    let (foreign, resumed) =
        prepare_run_todo_follow_up(&manager, "other-session", &todos, true).await;
    assert_eq!(
        foreign.len(),
        2,
        "another session's task cannot block this run"
    );
    assert!(resumed.is_none());
    finish.send(()).unwrap();
    manager
        .wait(&task.task_id, std::time::Duration::from_secs(2), false)
        .await
        .unwrap();
}

#[tokio::test]
async fn run_dependency_all_waits_resume_with_terminal_status_and_output() {
    for failed in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
        let (finish, wait) = tokio::sync::oneshot::channel();
        let task = manager
            .spawn_with_notify(
                "test",
                None,
                "cli-owned",
                true,
                true,
                move |path| async move {
                    let _ = wait.await;
                    tokio::fs::write(path, "dependency output sentinel").await?;
                    Ok(if failed {
                        crate::background::TaskResult::failed(
                            Some(17),
                            "dependency failure sentinel",
                        )
                    } else {
                        crate::background::TaskResult::completed(Some(0))
                    })
                },
            )
            .await;
        let todos = vec![dependency_todo("waiting", &[&task.task_id])];
        let mut followup = std::pin::pin!(prepare_run_todo_follow_up(
            &manager,
            "cli-owned",
            &todos,
            true
        ));
        assert!(
            tokio::time::timeout(STILL_WAITING, &mut followup)
                .await
                .is_err(),
            "all-wait work must not poke the model or enter completion gates"
        );
        assert!(!manager.status(&task.task_id).await.unwrap().wake);
        finish.send(()).unwrap();
        let (actionable, resumed) =
            tokio::time::timeout(std::time::Duration::from_secs(30), &mut followup)
                .await
                .unwrap();
        assert_eq!(actionable.len(), 1);
        let message = resumed.expect("completion resumes the model");
        assert!(message.contains("dependency output sentinel"));
        assert!(message.contains(if failed { "Failed" } else { "Completed" }));
        if failed {
            assert!(message.contains("dependency failure sentinel"));
        }
        assert!(message.contains("Do not retry failed tasks automatically"));
    }
}

#[tokio::test]
async fn run_dependency_waits_any_but_does_not_resume_still_blocked_todo() {
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
    let (finish_a, wait_a) = tokio::sync::oneshot::channel();
    let a = manager
        .spawn("test", "cli", |_| async move {
            let _ = wait_a.await;
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    let (finish_b, wait_b) = tokio::sync::oneshot::channel();
    let b = manager
        .spawn("test", "cli", |_| async move {
            let _ = wait_b.await;
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    let todos = vec![dependency_todo("both", &[&a.task_id, &b.task_id])];
    let mut followup = std::pin::pin!(prepare_run_todo_follow_up(&manager, "cli", &todos, true));
    assert!(
        tokio::time::timeout(STILL_WAITING, &mut followup)
            .await
            .is_err()
    );
    finish_b.send(()).unwrap();
    assert!(
        tokio::time::timeout(STILL_WAITING, &mut followup)
            .await
            .is_err(),
        "one finished dependency does not unblock a todo with another running dependency"
    );
    finish_a.send(()).unwrap();
    let (_, resumed) = tokio::time::timeout(std::time::Duration::from_secs(30), &mut followup)
        .await
        .unwrap();
    let message = resumed.unwrap();
    assert!(message.contains(&a.task_id));
    assert!(message.contains(&b.task_id));
}

#[tokio::test]
async fn run_dependency_unknown_stale_and_cancelled_do_not_wait_forever() {
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
    let task = manager
        .spawn("test", "cli", |_| async move {
            std::future::pending::<()>().await;
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    let mut stale = manager.status(&task.task_id).await.unwrap();
    stale.task_id = "legacy-task".to_string();
    stale.owner_pid = None;
    stale.owner_instance = None;
    tokio::fs::write(
        manager.status_path_for(&stale.task_id),
        serde_json::to_vec(&stale).unwrap(),
    )
    .await
    .unwrap();
    let mut orphan = stale.clone();
    orphan.task_id = "orphan-task".to_string();
    orphan.owner_pid = Some(999_999_999);
    orphan.owner_instance = Some("dead-owner".to_string());
    tokio::fs::write(
        manager.status_path_for(&orphan.task_id),
        serde_json::to_vec(&orphan).unwrap(),
    )
    .await
    .unwrap();
    let todos = vec![
        dependency_todo("unknown", &["missing"]),
        dependency_todo("stale", &["legacy-task"]),
        dependency_todo("orphan", &["orphan-task"]),
    ];
    let (actionable, resumed) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        prepare_run_todo_follow_up(&manager, "cli", &todos, true),
    )
    .await
    .unwrap();
    assert_eq!(actionable.len(), 3);
    assert!(resumed.is_none());
    assert_eq!(
        manager.status("orphan-task").await.unwrap().status,
        crate::bus::BackgroundTaskStatus::Failed
    );
    let todos = vec![dependency_todo("cancelled", &[&task.task_id])];
    let mut followup = std::pin::pin!(prepare_run_todo_follow_up(&manager, "cli", &todos, true));
    assert!(
        tokio::time::timeout(STILL_WAITING, &mut followup)
            .await
            .is_err()
    );
    manager.cancel(&task.task_id).await.unwrap();
    let (_, resumed) = tokio::time::timeout(std::time::Duration::from_secs(30), &mut followup)
        .await
        .unwrap();
    assert!(resumed.unwrap().to_lowercase().contains("cancel"));
}

#[path = "run_dependencies_ended.rs"]
mod ended;
