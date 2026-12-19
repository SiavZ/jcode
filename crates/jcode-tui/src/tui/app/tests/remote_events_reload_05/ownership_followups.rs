// Purpose: Exercise meaningful assessment changes, documented stops, reopened work and reloads.
// Invariants: Ignore cosmetic changes, respect attempt limits and scope saved decisions to the active session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/ownership_followups.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

fn save_unfinished_ownership_fixture(session_id: &str) {
    crate::todo::save_todos(
        session_id,
        &[crate::todo::TodoItem {
            id: "usb".to_string(),
            content: "Verify installer USB".to_string(),
            status: "completed".to_string(),
            confidence: Some(crate::todo::ConfidenceState::Verified),
            completion_confidence: Some(crate::todo::ConfidenceState::Verified),
            waiting_reason: None,
            requires_user_auth: None,
            waiting_on: Vec::new(),
            confidence_history: vec![crate::todo::ConfidenceState::Verified],
            ..Default::default()
        }],
    )
    .unwrap();
    crate::todo::save_goals(
        session_id,
        &[crate::todo::TodoGoal {
            difficulty: Some(crate::todo::Difficulty::Involved),
            delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
            autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
            iteration_maturity: Some(crate::todo::IterationMaturity::Improving),
            stopping_evidence: None,
            feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
            feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
            feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Partial),
            ..Default::default()
        }],
    )
    .unwrap();
}

fn dispatch_ownership_followup(app: &mut App) {
    assert!(app.schedule_auto_poke_followup_if_needed());
    assert_eq!(app.queued_messages.len(), 1);
    assert!(app.queued_messages[0].starts_with(crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE));
    app.queued_messages.clear();
    app.pending_queued_dispatch = false;
}

#[test]
fn ownership_gate_stops_on_unchanged_assessment_without_claiming_success() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.todo_final_response_requested = false;
        save_unfinished_ownership_fixture(&app.session.id);
        let goals = crate::todo::load_goals(&app.session.id).unwrap();
        dispatch_ownership_followup(&mut app);
        for _ in 0..5 {
            assert!(!app.schedule_auto_poke_followup_if_needed());
        }
        assert_eq!(app.todo_completion_gate_attempts, 1);
        assert!(app.auto_poke_incomplete_todos);
        assert!(!app.todo_final_response_requested);
        assert!(app.queued_messages.is_empty());
        assert_eq!(crate::todo::load_goals(&app.session.id).unwrap(), goals);
    });
}

#[test]
fn ownership_gate_ignores_cosmetic_assessment_changes() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        save_unfinished_ownership_fixture(&app.session.id);
        dispatch_ownership_followup(&mut app);
        for attempt in 0..App::TODO_COMPLETION_GATE_MAX_ATTEMPTS + 1 {
            let mut goals = crate::todo::load_goals(&app.session.id).unwrap();
            goals[0].stopping_evidence =
                Some(format!("Checked available hardware, attempt {attempt}"));
            goals[0].feedback_loop = Some(format!("Read-back check wording revision {attempt}"));
            crate::todo::save_goals(&app.session.id, &goals).unwrap();
            assert!(!app.schedule_auto_poke_followup_if_needed());
            assert_eq!(app.todo_completion_gate_attempts, 1);
            assert!(app.queued_messages.is_empty());
        }
        assert!(app.auto_poke_incomplete_todos);
        assert!(!app.todo_final_response_requested);
    });
}

#[test]
fn ownership_gate_rechecks_actual_gap_changes_and_respects_budget() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        save_unfinished_ownership_fixture(&app.session.id);
        let mut previous_message = None;
        for attempt in 0..=App::TODO_COMPLETION_GATE_MAX_ATTEMPTS {
            let mut goals = crate::todo::load_goals(&app.session.id).unwrap();
            // Alternate a delivery gap with an iteration gap, not just wording.
            let delivery_gap = attempt % 2 == 0;
            goals[0].delivery_state = Some(if delivery_gap {
                crate::todo::DeliveryState::PartiallyDelivered
            } else {
                crate::todo::DeliveryState::Delivered
            });
            goals[0].iteration_maturity = Some(if delivery_gap {
                crate::todo::IterationMaturity::OutcomeReached
            } else {
                crate::todo::IterationMaturity::Improving
            });
            crate::todo::save_goals(&app.session.id, &goals).unwrap();
            if attempt == App::TODO_COMPLETION_GATE_MAX_ATTEMPTS {
                assert!(!app.schedule_auto_poke_followup_if_needed());
            } else {
                assert!(app.schedule_auto_poke_followup_if_needed());
                assert_eq!(app.queued_messages.len(), 1);
                let message = app.queued_messages.pop().unwrap();
                assert!(message.starts_with(crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE));
                assert_ne!(previous_message.as_ref(), Some(&message));
                previous_message = Some(message);
                app.pending_queued_dispatch = false;
            }
        }
        assert!(!app.auto_poke_incomplete_todos);
        assert!(app.queued_messages.is_empty());
    });
}

#[test]
fn scheduling_and_remote_done_accept_documented_stops_and_requested_only_results() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for remote_done in [false, true] {
            for maturity in [
                crate::todo::IterationMaturity::ConstraintsExhausted,
                crate::todo::IterationMaturity::BudgetExhausted,
                crate::todo::IterationMaturity::PlateauConfirmed,
                crate::todo::IterationMaturity::OutcomeReached,
            ] {
                let mut app = create_test_app();
                app.auto_poke_incomplete_todos = true;
                app.auto_poke_default_on = false;
                app.is_remote = remote_done;
                let session_id = if remote_done {
                    let id = format!("ownership-accepted-{}", app.session.id);
                    app.remote_session_id = Some(id.clone());
                    id
                } else {
                    app.session.id.clone()
                };
                save_unfinished_ownership_fixture(&session_id);
                let mut goals = crate::todo::load_goals(&session_id).unwrap();
                goals[0].iteration_maturity = Some(maturity);
                goals[0].autonomy = Some(crate::todo::Autonomy::RequestedOnly);
                goals[0].stopping_evidence = Some(
                    "USB read-back passed. Target laptop is unavailable; no further check is possible.".into(),
                );
                // A partial outcome needs an explicit impossibility reason:
                // iteration stopping evidence alone does not retire delivery.
                // Requested-only success needs no additional ownership work.
                if maturity == crate::todo::IterationMaturity::OutcomeReached {
                    goals[0].delivery_state = Some(crate::todo::DeliveryState::Delivered);
                    goals[0].stopping_evidence = None;
                } else {
                    goals[0].cannot_complete = Some(
                        "The requested target-laptop check is impossible without the unavailable laptop."
                            .into(),
                    );
                }
                goals[0].difficulty = Some(crate::todo::Difficulty::Complex);
                crate::todo::save_goals(&session_id, &goals).unwrap();
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                for id in 42..44 {
                    if remote_done {
                        app.is_processing = true;
                        app.status = ProcessingStatus::Streaming;
                        app.current_message_id = Some(id);
                        app.handle_server_event(
                            crate::protocol::ServerEvent::Done { id },
                            &mut remote,
                        );
                    } else {
                        assert_eq!(app.schedule_auto_poke_followup_if_needed(), id == 42);
                    }
                    if id == 42 && !remote_done {
                        assert_eq!(
                            app.queued_messages,
                            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
                        );
                        assert!(app.pending_queued_dispatch);
                    } else {
                        assert!(app.queued_messages.is_empty());
                        assert!(!app.pending_queued_dispatch);
                    }
                    app.queued_messages.clear();
                    app.pending_queued_dispatch = false;
                }
                assert_eq!(app.auto_poke_incomplete_todos, remote_done);
                assert!(!app.todo_confidence_spike_challenged);
                assert!(app.hidden_queued_system_messages.is_empty());
                assert!(!app.display_messages().iter().any(|message| {
                    message
                        .content
                        .contains("Checking end-to-end ownership before finishing")
                }));
                assert_eq!(crate::todo::load_goals(&session_id).unwrap(), goals);
            }
        }
    });
}

#[test]
fn documented_iteration_stops_do_not_retire_partially_delivered_goals() {
    with_temp_jcode_home(|| {
        // Delivery follow-through is required even without quality reviews.
        write_test_config("[features]\ntodo_gate_digest = false\n");
        for maturity in [
            crate::todo::IterationMaturity::ConstraintsExhausted,
            crate::todo::IterationMaturity::BudgetExhausted,
            crate::todo::IterationMaturity::PlateauConfirmed,
        ] {
            let mut app = create_test_app();
            app.auto_poke_incomplete_todos = true;
            save_unfinished_ownership_fixture(&app.session.id);
            let mut goals = crate::todo::load_goals(&app.session.id).unwrap();
            goals[0].iteration_maturity = Some(maturity);
            goals[0].autonomy = Some(crate::todo::Autonomy::RequestedOnly);
            goals[0].stopping_evidence = Some(
                "The current approach stopped; the requested outcome is not yet delivered.".into(),
            );
            assert!(goals[0].cannot_complete.is_none());
            crate::todo::save_goals(&app.session.id, &goals).unwrap();

            assert!(app.schedule_auto_poke_followup_if_needed());
            assert_eq!(app.queued_messages.len(), 1);
            let message = app.queued_messages.pop().unwrap();
            assert!(message.starts_with(crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE));
            assert!(message.contains("the requested outcome is still undelivered"));
            app.pending_queued_dispatch = false;
            assert!(app.display_messages().iter().any(|message| {
                message
                    .content
                    .contains("Checking end-to-end ownership before finishing")
            }));
            assert_eq!(app.todo_completion_gate_attempts, 1);
            // An unchanged delivery gap gets one actionable nudge, not a loop
            // or a final-response handoff that falsely implies completion.
            assert!(!app.schedule_auto_poke_followup_if_needed());
            assert!(app.queued_messages.is_empty());
            assert!(!app.pending_queued_dispatch);
            assert!(!app.todo_final_response_requested);
            assert!(app.auto_poke_incomplete_todos);
            assert_eq!(app.todo_completion_gate_attempts, 1);
            assert_eq!(crate::todo::load_goals(&app.session.id).unwrap(), goals);
        }
    });
}

#[test]
fn ownership_gate_rearms_after_reopened_work_or_explicit_poke() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        save_unfinished_ownership_fixture(&app.session.id);
        dispatch_ownership_followup(&mut app);
        let mut todos = crate::todo::load_todos(&app.session.id).unwrap();
        todos[0].status = "in_progress".into();
        crate::todo::save_todos(&app.session.id, &todos).unwrap();
        assert!(app.schedule_auto_poke_followup_if_needed());
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        todos[0].status = "completed".into();
        crate::todo::save_todos(&app.session.id, &todos).unwrap();
        dispatch_ownership_followup(&mut app);
        assert!(!app.schedule_auto_poke_followup_if_needed());
        super::super::commands::disable_auto_poke(&mut app);
        app.auto_poke_incomplete_todos = true;
        dispatch_ownership_followup(&mut app);
    });
}

#[test]
fn ownership_gate_survives_reload_and_is_scoped_to_session() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        save_unfinished_ownership_fixture(&app.session.id);
        dispatch_ownership_followup(&mut app);
        app.save_input_for_reload(&app.session.id);
        let restored = App::restore_input_for_reload(&app.session.id).unwrap();
        let mut reloaded = create_test_app();
        reloaded.session.id = app.session.id.clone();
        reloaded.auto_poke_incomplete_todos = true;
        reloaded.apply_restored_reload_input(restored);
        assert!(!reloaded.schedule_auto_poke_followup_if_needed());
        reloaded.session.id.push_str("-different-session");
        save_unfinished_ownership_fixture(&reloaded.session.id);
        dispatch_ownership_followup(&mut reloaded);
    });
}

#[test]
fn remote_done_does_not_repeat_ownership_notice() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.remote_session_id = Some(format!("ownership-remote-{}", app.session.id));
        app.auto_poke_incomplete_todos = true;
        save_unfinished_ownership_fixture(app.remote_session_id.as_deref().unwrap());
        for id in 42..45 {
            app.is_processing = true;
            app.status = ProcessingStatus::Streaming;
            app.current_message_id = Some(id);
            app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote);
            assert!(app.queued_messages.is_empty());
            app.queued_messages.clear();
            app.pending_queued_dispatch = false;
        }
        assert_eq!(
            app.display_messages()
                .iter()
                .filter(|message| {
                    message
                        .content
                        .contains("Checking end-to-end ownership before finishing")
                })
                .count(),
            0
        );
    });
}
