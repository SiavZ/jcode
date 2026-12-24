// Purpose: Exercise goal delivery, countdowns and peer follow-ups across reloads.
// Invariants: Actionable goals rearm the budget. Peer reminders and finished work suppress duplicate prompts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/finished_cycles.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
#[test]
fn legacy_related_directions_do_not_queue_a_turn_before_or_after_local_reload() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = false;
        app.auto_poke_default_on = false;
        let id = app.session.id.clone();
        crate::todo::save_todos(
            &id,
            &[crate::todo::TodoItem {
                id: "initial".into(),
                content: "Build".into(),
                status: "completed".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let mut plan = crate::todo::TodoPlan::default();
        plan.future_work.push(crate::todo::FutureDirection {
            name: "Verify readback".into(),
            relevance: crate::todo::IntentRelevance::Related,
            promoted_in: None,
        });
        crate::todo::save_plan(&id, &plan).unwrap();
        assert!(!app.schedule_turn_end_followups_after_response(true));
        app.auto_poke_default_on = true;
        app.auto_poke_incomplete_todos = true;
        assert!(!app.schedule_turn_end_followups_after_response(true));
        assert!(app.queued_messages.is_empty());
        assert!(!app.pending_queued_dispatch);
        app.save_input_for_reload(&id);
        let mut reloaded = create_test_app();
        reloaded.session.id = id.clone();
        reloaded.auto_poke_default_on = true;
        reloaded.auto_poke_incomplete_todos = true;
        reloaded.apply_restored_reload_input(App::restore_input_for_reload(&id).unwrap());
        assert!(!reloaded.schedule_turn_end_followups_after_response(true));
        assert!(reloaded.queued_messages.is_empty());
        assert!(!reloaded.pending_queued_dispatch);
    });
}

#[test]
fn default_auto_poke_rechecks_undelivered_goal_but_not_completed_confidence() {
    with_temp_jcode_home(|| {
        assert!(!crate::config::config().features.todo_gate_digest);
        for confidence in [
            crate::todo::ConfidenceState::Speculative,
            crate::todo::ConfidenceState::Verified,
        ] {
            let mut app = create_test_app();
            app.auto_poke_incomplete_todos = true;
            crate::todo::save_todos(
                &app.session.id,
                &[crate::todo::TodoItem {
                    id: "done".into(),
                    content: "Finished work".into(),
                    status: "completed".into(),
                    completion_confidence: Some(confidence),
                    confidence_history: vec![
                        crate::todo::ConfidenceState::Speculative,
                        crate::todo::ConfidenceState::Verified,
                    ],
                    ..Default::default()
                }],
            )
            .expect("save completed todo");
            crate::todo::save_goals(
                &app.session.id,
                &[crate::todo::TodoGoal {
                    delivery_state: Some(crate::todo::DeliveryState::Undelivered),
                    ..Default::default()
                }],
            )
            .expect("save weak ownership");
            assert!(app.schedule_auto_poke_followup_if_needed());
            assert_eq!(app.queued_messages.len(), 1);
            assert!(app.queued_messages[0].contains("still undelivered"));
            assert!(!app.todo_confidence_spike_challenged);
            assert_eq!(app.todo_completion_gate_attempts, 1);
            assert!(
                !app.display_messages()
                    .iter()
                    .any(|message| message.content.contains("Double-checking"))
            );
        }
    });
}

#[test]
fn paused_login_does_not_hide_an_independent_undelivered_goal() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "login".into(),
                group: Some("account".into()),
                status: "pending".into(),
                requires_user_auth: Some(crate::todo::TodoUserAuth {
                    reason: "Only the user can log in".into(),
                }),
                ..Default::default()
            }],
        )
        .unwrap();
        crate::todo::save_goals(
            &app.session.id,
            &[crate::todo::TodoGoal {
                group: Some("offline".into()),
                delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
                ..Default::default()
            }],
        )
        .unwrap();
        assert!(app.schedule_turn_end_followups_after_response(true));
        assert_eq!(app.queued_messages.len(), 1);
        assert!(app.queued_messages[0].contains("offline"));
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        assert!(!app.schedule_turn_end_followups_after_response(true));
        assert!(app.queued_messages.is_empty());
    });
}

#[test]
fn auto_poke_stays_armed_when_a_turn_has_no_todos() {
    with_temp_jcode_home(|| {
        assert!(!crate::config::config().features.todo_gate_digest);
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;

        assert!(
            !app.schedule_auto_poke_followup_if_needed(),
            "no todos means nothing to poke about this turn"
        );
        assert!(
            app.auto_poke_incomplete_todos,
            "a todo-free turn must not disable the default-on feature"
        );

        // Later work with incomplete todos must still be poked.
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Finish the thing".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Plausible),
                ..Default::default()
            }],
        )
        .expect("save incomplete todo");

        assert!(
            app.schedule_auto_poke_followup_if_needed(),
            "incomplete todos on a later turn must still schedule a poke"
        );
    });
}

#[test]
fn local_two_tool_free_pokes_pause_until_a_new_prompt() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.start_visible_turn();
        let todos = [crate::todo::TodoItem {
            id: "deploy".into(),
            content: "Deploy".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        crate::todo::save_todos(&app.session.id, &todos).unwrap();
        for _ in 0..2 {
            assert!(app.schedule_turn_end_followups_after_response(true));
            let messages = std::mem::take(&mut app.queued_messages);
            app.pending_queued_dispatch = false;
            app.start_queued_turn_timing(&messages);
            app.session.add_message(
                crate::message::Role::Assistant,
                vec![crate::message::ContentBlock::Text {
                    text: "Waiting for confirmation".into(),
                    cache_control: None,
                }],
            );
        }
        assert!(!app.schedule_turn_end_followups_after_response(true));
        assert!(app.queued_messages.is_empty());
        assert!(!app.pending_queued_dispatch);
        assert_eq!(
            app.display_messages().last().unwrap().content,
            crate::todo::TOOL_FREE_POKE_NOTICE
        );
        assert!(app.auto_poke_incomplete_todos);
        app.start_queued_turn_timing(&["continue".into()]);
        assert!(app.schedule_turn_end_followups_after_response(true));
    });
}

#[test]
fn auto_poke_counts_down_and_restores_the_unchanged_todo_budget() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        let pending = |content: &str| crate::todo::TodoItem {
            id: "todo-1".to_string(),
            content: content.to_string(),
            status: "pending".to_string(),
            priority: "high".to_string(),
            confidence: Some(crate::todo::ConfidenceState::Plausible),
            ..Default::default()
        };

        crate::todo::save_todos(&app.session.id, &[pending("Wait for worker")]).expect("save");
        assert!(app.schedule_auto_poke_followup_if_needed());

        // Simulate dispatch and completion of the automatically poked turn.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        for expected in 2..=crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS {
            assert!(app.schedule_auto_poke_followup_if_needed());
            assert_eq!(app.auto_poke_attempts, expected);
            let left = crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS - expected;
            let notice = &app.display_messages().last().unwrap().content;
            assert!(
                notice.contains(&format!(
                    "{expected}/{}",
                    crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS
                )),
                "{notice}"
            );
            assert!(notice.contains(&format!("{left} left")), "{notice}");
            app.queued_messages.clear();
            app.pending_queued_dispatch = false;
        }
        assert!(
            !app.schedule_auto_poke_followup_if_needed(),
            "an unchanged list must stop once the retry budget is exhausted"
        );

        app.save_input_for_reload(&app.session.id);
        let restored = App::restore_input_for_reload(&app.session.id).expect("retry budget saved");
        let mut reloaded = create_test_app();
        reloaded.session.id = app.session.id.clone();
        reloaded.auto_poke_incomplete_todos = true;
        reloaded.auto_poke_default_on = true;
        reloaded.apply_restored_reload_input(restored);
        assert_eq!(
            reloaded.auto_poke_attempts,
            crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS
        );
        assert!(!reloaded.schedule_auto_poke_followup_if_needed());
        let notice = &reloaded.display_messages().last().unwrap().content;
        assert!(
            notice.starts_with("Auto-poke skipped:")
                && notice.contains(&crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS.to_string()),
            "{notice}"
        );
        app = reloaded;

        crate::todo::save_todos(&app.session.id, &[pending("Review worker result")])
            .expect("update");
        assert!(
            app.schedule_auto_poke_followup_if_needed(),
            "changing the todo list must re-arm the automatic nudge"
        );
        assert_eq!(app.auto_poke_attempts, 1);
        let notice = &app.display_messages().last().unwrap().content;
        assert!(
            notice.contains(&format!("1/{}", crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS))
                && notice.contains(&format!(
                    "{} left",
                    crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS - 1
                )),
            "{notice}"
        );

        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        crate::todo::save_todos(&app.session.id, &[]).expect("finish cycle");
        assert!(!app.schedule_auto_poke_followup_if_needed());
        crate::todo::save_todos(&app.session.id, &[pending("Review worker result")])
            .expect("start equivalent new cycle");
        assert!(
            app.schedule_auto_poke_followup_if_needed(),
            "an equivalent todo in a new cycle must receive one fresh nudge"
        );
    });
}

#[test]
fn peer_auto_poke_is_shown_and_suppresses_duplicate_local_poke() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Send the email".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Plausible),
                ..Default::default()
            }],
        )
        .expect("save incomplete todo");

        let poke = crate::todo::build_auto_poke_message(1);
        let owner = app.session.id.clone();
        app.is_remote = true;
        app.set_remote_prompt_history_session(&owner);
        app.handle_peer_user_message(Some(&owner), &poke);

        assert!(
            app.display_messages()
                .iter()
                .any(|msg| msg.role == "system" && msg.content.contains("1 incomplete todo")),
            "a poke sent by another window must be shown here too"
        );
        assert!(
            !app.display_messages().iter().any(|msg| msg.role == "user"),
            "a peer poke must not render as a user prompt"
        );
        assert!(
            !app.schedule_auto_poke_followup_if_needed(),
            "this window must not re-poke the same open work a peer already poked"
        );
    });
}

include!("auto_poke_cycles/finished_cycles.rs");
