// Purpose: Exercise review preferences, transcript paths, queued poke commands, timed loops and cloud handoff.
// Invariants: Honor explicit cancellation and defer automatic follow-ups during handoff without losing the armed state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// └── crates/jcode-tui/src/tui/app/tui_state.rs
use super::*;

#[test]
fn test_subagent_model_command_sets_and_resets_session_preference() {
    let mut app = create_test_app();

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/subagent-model gpt-5.4"
    ));
    assert_eq!(app.session.subagent_model.as_deref(), Some("gpt-5.4"));

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/subagent-model inherit"
    ));
    assert_eq!(app.session.subagent_model, None);
}

#[test]
fn test_autoreview_command_toggles_session_preference() {
    let mut app = create_test_app();

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/autoreview on"
    ));
    assert_eq!(app.session.autoreview_enabled, Some(true));
    assert!(app.autoreview_enabled);

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/autoreview off"
    ));
    assert_eq!(app.session.autoreview_enabled, Some(false));
    assert!(!app.autoreview_enabled);
}

#[test]
fn test_autojudge_command_toggles_session_preference() {
    let mut app = create_test_app();

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/autojudge on"
    ));
    assert_eq!(app.session.autojudge_enabled, Some(true));
    assert!(app.autojudge_enabled);

    assert!(super::super::commands::handle_session_command(
        &mut app,
        "/autojudge off"
    ));
    assert_eq!(app.session.autojudge_enabled, Some(false));
    assert!(!app.autojudge_enabled);
}

#[test]
fn test_transcript_path_command_reports_current_session_file() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let expected = crate::session::session_path(&app.session.id).expect("session path");

        assert!(super::super::commands::handle_session_command(
            &mut app,
            "/transcript path"
        ));

        assert!(app.display_messages().iter().any(|msg| {
            msg.content.contains("Transcript file:")
                && msg.content.contains(&expected.display().to_string())
        }));
    });
}

#[test]
fn test_poke_arms_auto_poke_until_todos_are_done() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Finish the remaining task".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        assert!(super::super::commands::handle_session_command(
            &mut app, "/poke"
        ));

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.pending_turn);
        assert!(app.display_messages().iter().any(|msg| {
            msg.content
                .contains("1 incomplete todo. We poked the agent")
                && msg.content.contains("/poke off")
        }));
    });
}

#[test]
fn test_poke_status_reports_current_state() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Finish the remaining task".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        assert!(super::super::commands::handle_session_command(
            &mut app,
            "/poke status"
        ));
        assert!(
            app.display_messages()
                .iter()
                .any(|msg| { msg.content.contains("Auto-poke: ON. 1 incomplete todo.") })
        );

        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.queued_messages
            .push(super::super::commands::build_poke_message(
                &super::super::commands::incomplete_poke_todos(&app),
            ));
        app.hidden_queued_system_messages.push(
            "All todos are done. Todo confidence summary:\n- Weighted completion confidence: 80%."
                .to_string(),
        );

        assert!(super::super::commands::handle_session_command(
            &mut app,
            "/poke status"
        ));
        assert!(app.display_messages().iter().any(|msg| {
            msg.content.contains("Auto-poke: ON. 1 incomplete todo.")
                && msg.content.contains("A follow-up poke is queued.")
                && msg.content.contains("A turn is currently running.")
        }));
    });
}

#[test]
fn test_poke_off_disarms_and_clears_queued_followup() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Keep going".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.auto_poke_incomplete_todos = true;
        app.pending_queued_dispatch = true;
        app.queued_messages
            .push(super::super::commands::build_poke_message(
                &super::super::commands::incomplete_poke_todos(&app),
            ));
        app.hidden_queued_system_messages.push(
            "All todos are done. Todo confidence summary:\n- Weighted completion confidence: 80%."
                .to_string(),
        );

        assert!(super::super::commands::handle_session_command(
            &mut app,
            "/poke off"
        ));

        assert!(!app.auto_poke_incomplete_todos);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages().is_empty());
        assert!(app.hidden_queued_system_messages.is_empty());
        assert_eq!(app.status_notice(), Some("Poke: OFF".to_string()));
        assert!(app.display_messages().iter().any(|msg| {
            msg.content.contains("Auto-poke disabled.")
                && msg.content.contains("Cleared 2 queued poke follow-ups")
        }));
    });
}

#[test]
fn test_poke_queues_when_turn_is_in_progress() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Finish the remaining task".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.is_processing = true;

        assert!(super::super::commands::handle_session_command(
            &mut app, "/poke"
        ));

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.is_processing);
        assert!(!app.cancel_requested);
        assert!(!app.pending_turn);
        assert_eq!(
            app.status_notice(),
            Some("Poke queued after current turn".to_string())
        );
        assert!(app.queued_messages().is_empty());
        assert!(app.display_messages().iter().any(|msg| {
            msg.content
                .contains("Poke queued. We'll re-check for unfinished todos after this turn")
        }));

        crate::todo::save_todos(
            &app.session.id,
            &[
                crate::todo::TodoItem {
                    lane_after: None,
                    lane_owner: None,
                    stage: None,
                    details: None,
                    group: None,
                    id: "todo-1".to_string(),
                    content: "Finish the remaining task".to_string(),
                    status: "pending".to_string(),
                    priority: "high".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: None,
                    completion_confidence: None,
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                },
                crate::todo::TodoItem {
                    lane_after: None,
                    lane_owner: None,
                    stage: None,
                    details: None,
                    group: None,
                    id: "todo-2".to_string(),
                    content: "Pick up the newly discovered task".to_string(),
                    status: "pending".to_string(),
                    priority: "medium".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: None,
                    completion_confidence: None,
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                },
            ],
        )
        .expect("save updated todos");

        super::super::local::finish_turn(&mut app);

        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages().len(), 1);
        assert!(app.queued_messages()[0].contains("You have 2 incomplete todos"));
        assert!(app.queued_messages()[0].contains("Pick up the newly discovered task"));
        assert!(!app.queued_messages()[0].contains("/poke off"));
    });
}

#[test]
fn test_btw_forks_even_when_turn_is_in_progress() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_processing = true;

        assert!(super::super::commands::handle_session_command(
            &mut app,
            "/btw should this fork context?"
        ));

        assert!(app.is_processing, "parent turn should keep running");
        assert!(app.queued_messages().is_empty());
        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(app.display_messages().iter().any(|msg| {
            msg.content.contains("created for the next prompt")
                || msg.content.contains("Next prompt launched in")
        }));
    });
}

#[test]
fn test_cloud_handoff_defers_turn_end_auto_poke_without_disarming_it() {
    with_temp_jcode_home(|| {
        for command in ["/cloud", "/local"] {
            let mut app = create_test_app();
            crate::todo::save_todos(
                &app.session.id,
                &[crate::todo::TodoItem {
                    lane_after: None,
                    lane_owner: None,
                    stage: None,
                    details: None,
                    group: None,
                    id: "open".into(),
                    content: "Continue on the destination".into(),
                    status: "in_progress".into(),
                    priority: "high".into(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: None,
                    completion_confidence: None,
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                }],
            )
            .unwrap();
            app.auto_poke_default_on = true;
            app.auto_poke_incomplete_todos = true;
            app.is_processing = true;
            let session = app.session.id.clone();
            assert!(super::super::commands_cloud::handle_cloud_command(
                &mut app, command, &session
            ));

            // The local completion path used to enqueue a poke here, which
            // immediately made the pending transfer fail its safety check.
            // Remote Done uses the same turn-end scheduling entry point.
            super::super::local::finish_turn(&mut app);
            assert!(app.pending_cloud_handoff.is_some());
            assert!(app.queued_messages.is_empty());
            assert!(!app.pending_queued_dispatch);
            assert!(app.auto_poke_incomplete_todos);
            assert!(app.last_auto_poke_fingerprint.is_none());
            assert!(app.peer_poke_fingerprint.is_none());

            // Cancellation restores normal scheduling, not a disabled poke.
            super::super::commands_cloud::handle_cloud_command(&mut app, "/cloud cancel", &session);
            assert!(app.schedule_turn_end_followups());
            assert!(!app.queued_messages.is_empty());
        }
    });
}

#[test]
fn timed_loop_requeues_and_stops() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        assert!(app.handle_timed_loop("/loop 0"));
        assert!(app.timed_loop.is_none());
        assert!(app.handle_timed_loop("/loop 0.5 test this"));
        assert!(app.queued_messages.pop().unwrap().contains("test this"));
        app.pending_queued_dispatch = false;
        assert!(app.schedule_turn_end_followups_after_response(true));
        assert!(app.handle_timed_loop("/loop stop"));
        assert!(app.queued_messages.is_empty());
        assert!(!app.pending_queued_dispatch);
        assert!(app.timed_loop.is_none());
    });
}
