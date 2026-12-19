// Purpose: Check confidence recovery, saved ownership assessments and repeated refusals.
// Invariants: Bound nudges, preserve completed challenges across reload and leave remote ownership decisions to the daemon.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/completion_gates.rs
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
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_reload_preserves_completed_confidence_spike_challenge() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let reload_session_id = format!("test-confidence-spike-reload-{}", std::process::id());
        app.todo_confidence_spike_challenged = true;
        app.save_input_for_reload(&reload_session_id);

        let restored = App::restore_input_for_reload(&reload_session_id)
            .expect("confidence challenge state should survive reload");
        let mut reloaded_app = create_test_app();
        reloaded_app.apply_restored_reload_input(restored);
        assert!(reloaded_app.todo_confidence_spike_challenged);

        crate::todo::save_todos(
            &reloaded_app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Validate release result".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Verified),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![
                    crate::todo::ConfidenceState::Speculative,
                    crate::todo::ConfidenceState::Verified,
                ],
                ..Default::default()
            }],
        )
        .expect("save completed todo");

        crate::todo::save_goals(
            &reloaded_app.session.id,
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

        // Pin the default so the clean-cycle finish disarms rather than
        // re-arming; this test is about the spike-challenge flag, not the
        // default-on re-arm behavior.
        reloaded_app.auto_poke_default_on = false;
        assert!(reloaded_app.schedule_auto_poke_followup_if_needed());
        assert!(!reloaded_app.auto_poke_incomplete_todos);
        assert!(reloaded_app.todo_confidence_spike_challenged);
        assert_eq!(
            reloaded_app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        assert!(reloaded_app.hidden_queued_system_messages.is_empty());
    });
}

#[test]
fn test_completion_gate_nudges_stop_after_budget_exhausted() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;

        // A completed todo with confidence below the gate threshold keeps the
        // completion gate failing on every check.
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Ship the fix".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Speculative),
                completion_confidence: Some(crate::todo::ConfidenceState::Speculative),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![crate::todo::ConfidenceState::Speculative],
                ..Default::default()
            }],
        )
        .expect("save low-confidence completed todo");
        // Isolate the confidence retry budget from the ownership gate, which
        // deliberately does not retry unchanged assessments.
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
        .expect("save passing ownership assessment");

        // Each scheduled nudge consumes budget. Simulate the dispatch loop by
        // clearing the queued state between iterations (as if the turn ran and
        // the model made no todo progress).
        for attempt in 0..App::TODO_COMPLETION_GATE_MAX_ATTEMPTS {
            assert!(
                app.schedule_auto_poke_followup_if_needed(),
                "attempt {attempt} should still schedule a gate nudge"
            );
            app.queued_messages.clear();
            app.pending_queued_dispatch = false;
        }

        // Budget exhausted: the gate must stop scheduling and disarm auto-poke
        // instead of looping forever (observed live as one API call per ~5s).
        assert!(
            !app.schedule_auto_poke_followup_if_needed(),
            "exhausted gate must not schedule another nudge"
        );
        assert!(!app.auto_poke_incomplete_todos);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
        assert!(app.hidden_queued_system_messages.is_empty());
        assert_eq!(app.todo_completion_gate_attempts, 0);
    });
}

#[test]
fn low_ownership_is_gated_after_the_completed_todo_was_saved() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Ship the complete workflow".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                group: Some("release".to_string()),
                confidence: Some(crate::todo::ConfidenceState::Verified),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![crate::todo::ConfidenceState::Verified],
                ..Default::default()
            }],
        )
        .expect("save completed todo");

        crate::todo::save_goals(
            &app.session.id,
            &[crate::todo::TodoGoal {
                group: Some("release".to_string()),
                delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
                closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Closed),
                feedback_loop: Some("run the end-to-end release check".to_string()),
                feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
                feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
                feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
                autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
                iteration_maturity: Some(crate::todo::IterationMaturity::OutcomeReached),
                ..Default::default()
            }],
        )
        .expect("save low-ownership goal");

        assert!(app.schedule_auto_poke_followup_if_needed());
        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages.len(), 1);
        assert!(app.queued_messages[0].contains("still undelivered"));

        let saved = crate::todo::load_todos(&app.session.id).expect("load saved todo");
        assert_eq!(saved[0].status, "completed");
    });
}

#[test]
fn remote_ownership_gate_is_not_evaluated_by_client() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.is_remote = true;
        let remote_session_id = format!("remote-ownership-{}", std::process::id());
        app.remote_session_id = Some(remote_session_id.clone());

        crate::todo::save_todos(
            &remote_session_id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Ship the complete workflow".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                group: Some("release".to_string()),
                confidence: Some(crate::todo::ConfidenceState::Verified),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![crate::todo::ConfidenceState::Verified],
                ..Default::default()
            }],
        )
        .expect("save remote completed todo");
        crate::todo::save_goals(
            &remote_session_id,
            &[crate::todo::TodoGoal {
                group: Some("release".to_string()),
                delivery_state: Some(crate::todo::DeliveryState::Delivered),
                autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
                iteration_maturity: Some(crate::todo::IterationMaturity::OutcomeReached),
                feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
                feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
                feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
                ..Default::default()
            }],
        )
        .expect("save remote goal assessment");

        assert!(!app.schedule_auto_poke_followup_if_needed());
        assert!(app.queued_messages.is_empty());
        assert!(!app.pending_queued_dispatch);
        assert!(app.auto_poke_incomplete_todos);
    });
}

/// Repeated provider guardrail refusals must trip the circuit breaker and
/// disarm auto-poke instead of re-sending the refused request forever
/// (observed live: `[guardrail] ... refusal` alternating with
/// `Auto-poking: N incomplete todos` every ~7s, one refused API call each).
#[test]
fn test_repeated_guardrail_refusals_stop_auto_poke_loop() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();

        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Never-finishing task".to_string(),
                status: "in_progress".to_string(),
                priority: "high".to_string(),
                ..Default::default()
            }],
        )
        .expect("save incomplete todo");

        let run_refused_turn = |app: &mut App, remote: &mut _, id: u64| {
            app.is_processing = true;
            app.status = ProcessingStatus::Streaming;
            app.current_message_id = Some(id);
            app.handle_server_event(
                crate::protocol::ServerEvent::ProviderGuardrail {
                    stop_reason: Some("refusal".to_string()),
                    message: "Provider guardrail stopped the response (stop_reason: refusal)."
                        .to_string(),
                },
                remote,
            );
            app.handle_server_event(crate::protocol::ServerEvent::Done { id }, remote);
            // Simulate the queued poke actually dispatching before the next turn.
            app.queued_messages.clear();
            app.hidden_queued_system_messages.clear();
            app.pending_queued_dispatch = false;
        };

        // First refusal: still under budget, auto-poke may schedule again.
        run_refused_turn(&mut app, &mut remote, 1);
        assert!(
            app.auto_poke_incomplete_todos,
            "one refusal alone must not disarm auto-poke"
        );
        assert_eq!(app.consecutive_guardrail_stops, 1);

        // Second consecutive refusal: circuit breaker must trip.
        run_refused_turn(&mut app, &mut remote, 2);
        assert!(
            !app.auto_poke_incomplete_todos,
            "repeated refusals must disarm auto-poke"
        );
        assert!(
            app.queued_messages.is_empty(),
            "no poke follow-up may stay queued after the breaker trips"
        );
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.role == "system" && m.content.contains("refused")),
            "the user should be told why auto-poke stopped"
        );

        // A successful turn resets the streak once auto-poke is re-armed.
        commands::activate_auto_poke(&mut app);
        assert_eq!(app.consecutive_guardrail_stops, 0);
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(3);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 3 }, &mut remote);
        assert_eq!(app.consecutive_guardrail_stops, 0);
        assert!(
            app.auto_poke_incomplete_todos,
            "a clean turn must keep auto-poke armed"
        );
    });
}
