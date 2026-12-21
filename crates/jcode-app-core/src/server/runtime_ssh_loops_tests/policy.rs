// Purpose: Check follow-up policy, pause state and workflow controls across reloads.
use super::*;

#[test]
fn persisted_policy_keeps_unchanged_todo_retry_budget_across_reload() {
    let mut state = enabled_state();
    let snapshot = open_snapshot();
    for _ in 0..todo::followup::INCOMPLETE_TODO_MAX_ATTEMPTS {
        assert!(next_followup(&mut state, &snapshot).follow_up.is_some());
        state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    }
    for _ in 0..5 {
        assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
    }
    let mut progress = snapshot;
    progress.todos[0].content.push_str(" with new progress");
    assert!(next_followup(&mut state, &progress).follow_up.is_some());
}

#[test]
fn failed_followup_preserves_auto_poke_across_reload_and_respects_stop() {
    let mut state = enabled_state();
    let snapshot = open_snapshot();
    assert!(next_followup(&mut state, &snapshot).follow_up.is_some());
    record_followup_error(&mut state, &"502 Bad Gateway");
    state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(state.poke_enabled);
    assert!(next_followup(&mut state, &snapshot).follow_up.is_some());

    state.poke_enabled = false;
    state.policy.disable();
    state.last_notice = Some("Stopped".into());
    record_followup_error(&mut state, &"502 Bad Gateway");
    assert_eq!(state.last_notice.as_deref(), Some("Stopped"));
    assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
}

#[test]
fn failed_workflow_pauses_even_with_auto_poke_off() {
    let mut state = LoopState {
        workflow: Some(Workflow {
            kind: "refactor".into(),
            plan_only: false,
            focus: None,
            active: true,
        }),
        ..Default::default()
    };
    record_followup_error(&mut state, &"502 Bad Gateway");
    assert!(!state.workflow.as_ref().unwrap().active);
    assert!(state.last_notice.unwrap().contains("/refactor resume"));
}

#[test]
fn paused_plan_and_unregistered_sessions_never_continue() {
    let snapshot = open_snapshot();
    assert!(
        next_followup(&mut LoopState::default(), &snapshot)
            .follow_up
            .is_none()
    );
    for (active, plan_only) in [(false, false), (true, true)] {
        let mut state = enabled_state();
        state.workflow = Some(Workflow {
            kind: "improve".into(),
            active,
            plan_only,
            focus: None,
        });
        let decision = next_followup(&mut state, &snapshot);
        assert!(decision.follow_up.is_none());
        let reason = if active { "plan-only" } else { "stopped" };
        assert!(decision.notice.unwrap().contains(reason));
        assert!(
            next_followup(&mut state, &Default::default())
                .notice
                .is_none()
        );
    }
}

#[test]
fn delegated_work_waits_without_nagging_the_root_or_hiding_independent_work() {
    let mut snapshot = open_snapshot();
    let mut state = enabled_state();
    snapshot.todos[0].assigned_to = Some("worker".into());
    snapshot.running_workers.push("worker".into());
    for _ in 0..5 {
        assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
    }
    let mut independent = open_snapshot().todos.remove(0);
    independent.content = "root work".into();
    snapshot.todos.push(independent);
    let message = next_followup(&mut state, &snapshot)
        .follow_up
        .unwrap()
        .message;
    assert!(message.contains("root work"));
    assert!(!message.contains("finish remote work"));
    snapshot.running_workers.clear();
    assert!(
        next_followup(&mut state, &snapshot)
            .follow_up
            .unwrap()
            .message
            .contains("finish remote work")
    );
}

#[test]
fn blockers_and_running_tasks_pause_without_consuming_retry_budget() {
    let mut snapshot = open_snapshot();
    let mut state = enabled_state();
    snapshot.todos[0].waiting_on = vec!["task-remote".into()];
    snapshot.running_background_tasks = vec!["task-remote".into()];
    for _ in 0..10 {
        assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
    }
    snapshot.running_background_tasks.clear();
    assert!(next_followup(&mut state, &snapshot).follow_up.is_some());
    snapshot.todos[0].requires_user_auth = Some(todo::TodoUserAuth {
        reason: "Owner must approve access".into(),
    });
    assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
    snapshot.todos[0].requires_user_auth = None;
    assert!(next_followup(&mut state, &snapshot).follow_up.is_some());
    snapshot.goals = vec![todo::TodoGoal {
        cannot_complete: Some("Target host was decommissioned".into()),
        ..Default::default()
    }];
    assert!(next_followup(&mut state, &snapshot).follow_up.is_none());
    snapshot.goals.clear();
    assert!(next_followup(&mut state, &snapshot).follow_up.is_some());
}

#[test]
fn state_files_are_session_scoped_and_invalid_ids_cannot_escape() {
    let root = tempfile::tempdir().unwrap();
    let first = state_path_at(root.path(), "session_remote-a").unwrap();
    let second = state_path_at(root.path(), "session_remote-b").unwrap();
    crate::storage::write_json(&first, &enabled_state()).unwrap();
    assert!(read_state(&first).unwrap().poke_enabled);
    assert!(!read_state(&second).unwrap().poke_enabled);
    for bad in [
        "",
        "..",
        "../session",
        "/absolute",
        "session/name",
        "session\\name",
    ] {
        assert!(state_path_at(root.path(), bad).is_err(), "{bad}");
    }
    let corrupt = root.path().join("corrupt.json");
    std::fs::write(&corrupt, "not json").unwrap();
    assert!(read_state(&corrupt).is_err());
    let unsupported = root.path().join("future.json");
    let mut future = enabled_state();
    future.version = 99;
    crate::storage::write_json(&unsupported, &future).unwrap();
    assert!(read_state(&unsupported).is_err());
}

#[test]
fn launch_prompts_keep_plan_and_refactor_review_semantics() {
    for kind in ["improve", "refactor"] {
        let mut workflow = Workflow {
            kind: kind.into(),
            plan_only: true,
            focus: Some("parser".into()),
            active: true,
        };
        let prompt = launch_prompt(&workflow, false);
        assert!(prompt.contains("Do not edit files"));
        assert!(prompt.contains("parser"));
        workflow.plan_only = false;
        let prompt = launch_prompt(&workflow, true);
        assert!(prompt.contains("Resume the persisted"));
        assert!(prompt.contains("validate meaningful changes"));
        if kind == "refactor" {
            assert!(prompt.contains("independent read-only review"));
        }
    }
    assert!(!handles("improvement"));
    assert!(!handles("refactoring"));
    for command in ["poke", "improve", "refactor", "fix"] {
        assert!(handles(command));
    }
}

#[test]
fn poke_pause_rearms_on_next_user_turn_while_explicit_off_stays_off() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());

    let session_id = "session_escape_rearm_test";
    initialize_remote_session(session_id, true).unwrap();
    todo::save_todos(session_id, &open_snapshot().todos).unwrap();
    assert!(
        read_state(&state_path(session_id).unwrap())
            .unwrap()
            .poke_enabled
    );

    // Escape pauses auto-poke for the cancelled turn and records pause metadata.
    let (paused, _) = control(session_id, "poke", &["pause".into()])
        .unwrap()
        .unwrap();
    assert_eq!(paused["poke_enabled"], false);
    let state = read_state(&state_path(session_id).unwrap()).unwrap();
    let paused_at = state.paused_at_unix_secs.unwrap();
    let initial_fp = state.paused_todo_fingerprint.clone();
    assert!(!state.poke_enabled);
    assert!(state.rearm_on_user_turn);
    assert!(!state.user_prompt_since_pause);

    // Timeout alone without a user prompt does NOT re-arm.
    let mut no_prompt_state = state.clone();
    assert!(
        maybe_rearm_paused_state(
            session_id,
            &mut no_prompt_state,
            paused_at + INTERRUPT_PAUSE_REARM_SECS,
            initial_fp.as_deref()
        )
        .is_none()
    );
    assert!(!no_prompt_state.poke_enabled);

    // A user prompt alone before the 5-minute timeout does NOT re-arm yet,
    // but marks user_prompt_since_pause = true.
    assert!(!rearm_on_user_turn(session_id).unwrap());
    let mut state = read_state(&state_path(session_id).unwrap()).unwrap();
    assert!(!state.poke_enabled);
    assert!(state.user_prompt_since_pause);

    // Once 5 minutes have elapsed AND a user prompt has been sent, it re-arms.
    assert!(
        maybe_rearm_paused_state(
            session_id,
            &mut state,
            paused_at + 10,
            initial_fp.as_deref()
        )
        .is_none()
    );
    assert_eq!(
        maybe_rearm_paused_state(
            session_id,
            &mut state,
            paused_at + INTERRUPT_PAUSE_REARM_SECS,
            initial_fp.as_deref()
        ),
        Some("pause_timeout_and_user_turn")
    );
    assert!(state.poke_enabled);
    assert!(!state.rearm_on_user_turn);
    assert!(!state.user_prompt_since_pause);

    // Explicit /poke off stays off even after user prompt and timeout.
    control(session_id, "poke", &["on".into()])
        .unwrap()
        .unwrap();
    let (stopped, _) = control(session_id, "poke", &["off".into()])
        .unwrap()
        .unwrap();
    assert_eq!(stopped["poke_enabled"], false);
    assert!(!rearm_on_user_turn(session_id).unwrap());
    let state = read_state(&state_path(session_id).unwrap()).unwrap();
    assert!(!state.poke_enabled);
    assert!(!state.rearm_on_user_turn);

    // Pausing when already off does not arm re-enable.
    control(session_id, "poke", &["pause".into()])
        .unwrap()
        .unwrap();
    assert!(!rearm_on_user_turn(session_id).unwrap());
    assert!(
        !read_state(&state_path(session_id).unwrap())
            .unwrap()
            .poke_enabled
    );

    // Todo update after Escape re-arms immediately regardless of timeout.
    control(session_id, "poke", &["on".into()])
        .unwrap()
        .unwrap();
    control(session_id, "poke", &["pause".into()])
        .unwrap()
        .unwrap();
    let mut state = read_state(&state_path(session_id).unwrap()).unwrap();
    assert_eq!(
        maybe_rearm_paused_state(
            session_id,
            &mut state,
            paused_at + 1,
            Some("[{\"changed\":true}]")
        ),
        Some("todos_updated_after_interrupt")
    );
    assert!(state.poke_enabled);
}
