// Purpose: Check auto-poke after all todos of a cycle are done.
// Invariants: A finished cycle rearms only when auto-poke is on by default, and stale pokes are dropped.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/finished_cycles.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: serde_json [test]
// └── external: std [test]
#[test]
fn completed_cycle_rearms_auto_poke_only_when_default_on() {
    with_temp_jcode_home(|| {
        let completed = |id: &str| crate::todo::TodoItem {
            id: id.to_string(),
            content: "Done".to_string(),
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
        };

        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;
        crate::todo::save_todos(&app.session.id, &[completed("todo-1")]).expect("save");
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
        assert!(app.schedule_auto_poke_followup_if_needed());
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        assert!(!app.schedule_auto_poke_followup_if_needed());
        assert!(
            app.auto_poke_incomplete_todos,
            "default-on auto-poke should cover the next batch of work too"
        );

        // The final handoff must stay latched across a client reload too.
        app.save_input_for_reload(&app.session.id);
        let restored = App::restore_input_for_reload(&app.session.id)
            .expect("final handoff should survive reload");
        let mut reloaded = create_test_app();
        reloaded.session.id = app.session.id.clone();
        reloaded.auto_poke_incomplete_todos = true;
        reloaded.auto_poke_default_on = true;
        reloaded.apply_restored_reload_input(restored);
        assert_eq!(
            reloaded.final_response_todo_fingerprint,
            app.final_response_todo_fingerprint
        );
        assert!(reloaded.todo_final_response_requested);
        app = reloaded;

        // An overdue timed review alone must not restart finished work.
        let review_path = crate::storage::jcode_dir()
            .expect("jcode home")
            .join("todos")
            .join(format!("{}-review-state.json", app.session.id));
        crate::storage::write_json_fast(
            &review_path,
            &serde_json::json!({
                "cycle_started_at": "2020-01-01T00:00:00Z",
                "review_delivered": false,
            }),
        )
        .expect("age review");

        // A late observation must not resurrect gates after the final answer,
        // even when the scheduler is called repeatedly with the same todo state.
        crate::todo::append_gate_observations(
            &app.session.id,
            &[crate::todo::GateObservation {
                kind: crate::todo::GateObservationKind::IntentUnderstanding,
                group: None,
                state: Some("uncertain".to_string()),
            }],
        )
        .expect("record late observation");
        for _ in 0..3 {
            assert!(!app.schedule_auto_poke_followup_if_needed());
            assert!(app.queued_messages.is_empty());
            assert!(!app.pending_queued_dispatch);
        }

        // Rewriting identical data is not a new cycle either.
        crate::todo::save_todos(&app.session.id, &[completed("todo-1")]).expect("save");
        assert!(!app.schedule_auto_poke_followup_if_needed());

        assert!(
            crate::todo::take_long_session_review_if_due(&app.session.id)
                .expect("the final-response guard must not consume the timed review")
        );

        // A real todo change re-arms the quality checks and final handoff.
        let mut changed = completed("todo-1");
        changed.completion_confidence = Some(crate::todo::ConfidenceState::Plausible);
        crate::todo::save_todos(&app.session.id, &[changed]).expect("save changed todo");
        assert!(app.schedule_auto_poke_followup_if_needed());
        // Default-off quality reviews must not buy a validation turn.
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        assert!(app.todo_final_response_requested);
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        crate::todo::save_todos(&app.session.id, &[completed("todo-1")]).expect("save validated");
        assert!(app.schedule_auto_poke_followup_if_needed());
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );

        // An explicit /poke off must stick.
        let mut app = create_test_app();
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;
        crate::tui::app::commands::disable_auto_poke(&mut app);
        crate::todo::save_todos(&app.session.id, &[completed("todo-2")]).expect("save");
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
        app.auto_poke_incomplete_todos = true; // pretend a stale arm survived
        app.todo_final_response_requested = true; // final handoff already delivered
        assert!(!app.schedule_auto_poke_followup_if_needed());
        assert!(
            !app.auto_poke_incomplete_todos,
            "/poke off must not be undone by the default-on re-arm"
        );
    });
}

#[test]
fn stale_incomplete_todo_poke_is_dropped_once_todos_are_done() {
    with_temp_jcode_home(|| {
        let app = create_test_app();
        let done = crate::todo::TodoItem {
            id: "todo-1".to_string(),
            content: "Ship it".to_string(),
            status: "completed".to_string(),
            priority: "high".to_string(),
            ..Default::default()
        };
        crate::todo::save_todos(&app.session.id, std::slice::from_ref(&done)).expect("save");
        let mut pending = done.clone();
        pending.status = "pending".to_string();
        let poke = crate::todo::build_actionable_poke_message(&[pending]);

        let mut queued = vec![poke.clone(), "real follow-up".to_string()];
        super::commands::drop_stale_incomplete_todo_pokes(&app, &mut queued);
        assert_eq!(queued, vec!["real follow-up".to_string()]);

        let mut gated = vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()];
        super::commands::drop_stale_incomplete_todo_pokes(&app, &mut gated);
        assert_eq!(gated.len(), 1, "non incomplete-todo continuations are kept");

        crate::todo::save_todos(&app.session.id, &[done]).expect("save");
        let mut open_case = vec![poke];
        let mut todo = crate::todo::load_todos(&app.session.id).unwrap();
        todo[0].status = "in_progress".to_string();
        crate::todo::save_todos(&app.session.id, &todo).expect("save");
        super::commands::drop_stale_incomplete_todo_pokes(&app, &mut open_case);
        assert_eq!(open_case.len(), 1, "poke is kept while todos are open");
    });
}
