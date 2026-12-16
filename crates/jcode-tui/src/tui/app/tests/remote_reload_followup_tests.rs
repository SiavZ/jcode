// Purpose: Check gate digests, peer prompts and recovery of held drafts after reload.
// Invariants: Digests require opt-in and run once. Restoring a held payload preserves newer composer text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
#[test]
fn test_gate_digest_is_disabled_at_turn_end() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;

        // Completed work with validated confidence satisfies the completion gate.
        // A stale observation must not delay the normal final-response handoff.
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Speed up the parser".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Verified),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![
                    crate::todo::ConfidenceState::Validated,
                    crate::todo::ConfidenceState::Verified,
                ],
                ..Default::default()
            }],
        )
        .expect("save completed todo");

        crate::todo::save_goals(
            &app.session.id,
            &[crate::todo::TodoGoal {
                delivery_state: Some(crate::todo::DeliveryState::Delivered),
                autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
                iteration_maturity: Some(crate::todo::IterationMaturity::OutcomeReached),
                feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
                feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
                feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
                ..Default::default()
            }],
        )
        .expect("save passing goal");

        // A point that was flagged during the turn and never resolved.
        crate::todo::append_gate_observations(
            &app.session.id,
            &[crate::todo::GateObservation {
                kind: crate::todo::GateObservationKind::IntentUnderstanding,
                group: None,
                state: Some(
                    crate::todo::IntentUnderstanding::Partial
                        .as_str()
                        .to_string(),
                ),
            }],
        )
        .expect("record observation");

        assert!(
            app.schedule_auto_poke_followup_if_needed(),
            "normal completion should still request the final response"
        );
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        assert!(!app.todo_gate_digest_delivered);
        assert!(app.display_messages().iter().all(|message| {
            !message
                .content
                .contains("double-check this turn's weak points")
        }));
        // Discarded without delivering a review.
        assert!(
            crate::todo::load_gate_observations(&app.session.id)
                .expect("reload")
                .is_empty()
        );

        // Simulate the final-response turn completing. No extra turn is queued.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        assert!(!app.schedule_auto_poke_followup_if_needed());
        assert!(app.queued_messages.is_empty());
        assert!(!app.todo_gate_digest_delivered);
    });
}

#[test]
fn test_gate_digest_explicit_opt_in_runs_once_before_completion() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "digest-opt-in".into(),
                content: "Ship the fix".into(),
                status: "completed".into(),
                priority: "high".into(),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                ..Default::default()
            }],
        )
        .unwrap();
        let observations = [crate::todo::GateObservation {
            kind: crate::todo::GateObservationKind::IntentUnderstanding,
            group: None,
            state: Some("partial".into()),
        }];
        crate::todo::append_gate_observations(&app.session.id, &observations).unwrap();
        // /poke off still displays the completion report, but never sends a digest.
        app.auto_poke_incomplete_todos = false;
        app.auto_poke_default_on = false;
        assert!(!app.schedule_auto_poke_followup_if_needed());
        assert!(
            app.display_messages()
                .iter()
                .any(|message| message.title.as_deref() == Some("Todo completion"))
        );
        app.auto_poke_incomplete_todos = true;
        assert!(app.schedule_auto_poke_followup_if_needed());
        assert!(app.todo_gate_digest_delivered);
        assert_eq!(app.queued_messages.len(), 1);
        assert!(app.queued_messages[0].starts_with(crate::todo::TODO_GATE_DIGEST_PREFIX));
        assert!(
            crate::todo::load_gate_observations(&app.session.id)
                .unwrap()
                .is_empty()
        );
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        // Repeated observations cannot buy another aggregate turn this cycle.
        crate::todo::append_gate_observations(&app.session.id, &observations).unwrap();
        assert!(app.schedule_auto_poke_followup_if_needed());
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        assert!(!app.schedule_auto_poke_followup_if_needed());
    });
}

// Regression: auto-poke is on by default (`features.auto_poke`), but the
// scheduler used to disarm it permanently the first time a turn ended with no
// todo list at all, and again whenever a cycle completed. In practice that
// meant the default-on feature switched itself off within the first few turns
// of every session and never poked again, which is exactly what the logs
// showed (`AUTO_POKE_DECISION action=disarm reason=no_todos` on nearly every
// session, followed by no pokes for the rest of the day).
include!("auto_poke_cycles.rs");

#[test]
fn peer_user_prompt_renders_as_user_message() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let owner = app.session.id.clone();
        app.is_remote = true;
        app.set_remote_prompt_history_session(&owner);
        app.handle_peer_user_message(Some(&owner), "can you show me what he sent?");
        assert!(
            app.display_messages()
                .iter()
                .any(|msg| msg.role == "user" && msg.content == "can you show me what he sent?")
        );
    });
}

#[test]
fn retained_held_draft_reload_keeps_a_newer_composer_and_restores_owned_payload_with_undo() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.input = "literal [image 1] ".into();
        app.cursor_pos = app.input.len();
        app.handle_paste("pasted line\n".repeat(10));
        app.pending_images
            .push(("image/png".into(), "held-image".into()));
        app.ensure_input_image_markers();
        let draft = super::input::take_prepared_input(&mut app);
        let raw = draft.raw_input.clone();
        let expanded = draft.expanded.clone();
        app.current_message_id = Some(12);
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: draft.expanded.clone(),
            images: draft.images.clone(),
            is_system: false,
            system_reminder: None,
            auto_retry: false,
            retry_attempts: 1,
            overload_attempts: 0,
            retry_at: None,
        });
        app.last_submitted_draft = Some((Some(12), draft));
        app.input = "new draft".into();
        app.cursor_pos = app.input.len();
        app.save_input_for_reload("retained-reload-draft");
        let restored = App::restore_input_for_reload("retained-reload-draft").expect("saved draft");
        assert_eq!(restored.input, "new draft");
        assert!(!restored.submit_on_restore);
        assert!(restored.rate_limit_pending_message.is_some());
        assert!(restored.rate_limit_reset.is_some());
        let mut after = create_test_app();
        after.is_remote = true;
        after.apply_restored_reload_input(restored);
        after.restore_terminal_remote_retry_input();
        assert_eq!(after.input, "new draft");
        assert!(after.pending_images.is_empty());
        after.undo_input_change();
        assert_eq!(after.input, raw);
        assert_eq!(after.pending_images[0].1, "held-image");
        assert_eq!(
            super::input::take_prepared_input(&mut after).expanded,
            expanded
        );
    });
}
