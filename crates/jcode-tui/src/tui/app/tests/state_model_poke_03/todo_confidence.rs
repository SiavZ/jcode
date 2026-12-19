// Purpose: Finish turns with incomplete tasks, completed tasks and abrupt confidence changes.
// Invariants: Queue hidden summaries only when appropriate and challenge unsupported confidence jumps once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
use super::*;

#[test]
fn test_finish_turn_auto_pokes_again_when_todos_remain() {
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
                status: "in_progress".to_string(),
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
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages().len(), 1);
        assert!(app.queued_messages()[0].contains("Keep working on them."));
    });
}

#[test]
fn test_finish_turn_auto_poke_queues_confidence_summary_when_todos_done() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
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
                    content: "Finish risky provider path".to_string(),
                    status: "completed".to_string(),
                    priority: "high".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: Some(crate::todo::ConfidenceState::Plausible),
                    completion_confidence: Some(crate::todo::ConfidenceState::Plausible),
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
                    content: "Document straightforward behavior".to_string(),
                    status: "completed".to_string(),
                    priority: "medium".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: Some(crate::todo::ConfidenceState::Plausible),
                    completion_confidence: Some(crate::todo::ConfidenceState::Plausible),
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                },
            ],
        )
        .expect("save todos");

        crate::todo::save_goals(
            &app.session.id,
            &[crate::todo::TodoGoal {
                delivery_state: Some(crate::todo::DeliveryState::Delivered),
                autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
                iteration_maturity: Some(crate::todo::IterationMaturity::OutcomeReached),
                closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Closed),
                feedback_loop: Some("verify completed work".to_string()),
                feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
                feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
                feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
                ..Default::default()
            }],
        )
        .expect("save goal delivery state");

        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages.len(), 1);
        let summary = app.queued_messages[0].clone();
        let summary = &summary;
        assert!(super::super::commands::is_poke_message(summary));
        assert!(super::super::commands::is_todo_confidence_summary_message(
            summary
        ));
        assert!(summary.starts_with(crate::todo::TODO_COMPLETION_CONTINUATION_MESSAGE));
        // The continuation self-identifies as an automated follow-up so the model
        // does not mistake it for a user message, but never discloses private
        // calibration details.
        assert!(summary.starts_with("[auto]"));
        assert!(!summary.to_ascii_lowercase().contains("threshold"));
        // The model is told exactly which completed todos to recheck.
        assert!(summary.contains("Finish risky provider path"));
        assert!(summary.contains("Document straightforward behavior"));
        assert!(
            app.display_messages()
                .iter()
                .any(|msg| msg.content.contains("Double-checking confidence"))
        );

        // Dispatching the follow-up does not disarm the gate. If the model
        // finishes another turn without improving completion confidence, the
        // same validation follow-up is queued again.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);
        assert!(app.auto_poke_incomplete_todos);
        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages.len(), 1);

        // Once the model records sufficient completion confidence through the
        // todo tool, the next completion check requests one clean final answer.
        let mut validated = crate::todo::load_todos(&app.session.id).expect("load todos");
        for todo in &mut validated {
            todo.completion_confidence = Some(crate::todo::ConfidenceState::Verified);
            todo.confidence_history = match todo.id.as_str() {
                "todo-1" => vec![
                    crate::todo::ConfidenceState::Speculative,
                    crate::todo::ConfidenceState::Plausible,
                    crate::todo::ConfidenceState::Validated,
                    crate::todo::ConfidenceState::Verified,
                ],
                _ => vec![
                    crate::todo::ConfidenceState::Validated,
                    crate::todo::ConfidenceState::Verified,
                ],
            };
        }
        crate::todo::save_todos(&app.session.id, &validated).expect("save validated todos");
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);
        // Auto-poke is default-on, so a completed cycle re-arms for the next
        // batch of work rather than silently switching the feature off.
        assert_eq!(app.auto_poke_incomplete_todos, app.auto_poke_default_on);
        assert!(app.pending_queued_dispatch);
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );
        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(!app.display_messages().iter().any(|msg| {
            msg.content
                .contains("All todos done. Completion confidence: verified.")
        }));

        // The final-answer turn itself must not enqueue another final-answer
        // turn, otherwise a successfully completed cycle loops forever.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
    });
}

#[test]
fn test_todo_completion_gate_detects_abrupt_confidence_increase() {
    let summary = super::super::commands::todo_confidence_summary(&[crate::todo::TodoItem {
        status: "completed".to_string(),
        priority: "high".to_string(),
        confidence: Some(crate::todo::ConfidenceState::Speculative),
        completion_confidence: Some(crate::todo::ConfidenceState::Verified),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        confidence_history: vec![
            crate::todo::ConfidenceState::Speculative,
            crate::todo::ConfidenceState::Verified,
        ],
        ..Default::default()
    }]);

    assert_eq!(
        summary.completion_average,
        Some(crate::todo::ConfidenceState::Verified)
    );
    assert!(!summary.completion_confidence_needs_validation);
    assert!(summary.confidence_spike_detected);
    assert!(summary.needs_more_work);
}

#[test]
fn test_todo_completion_gate_allows_evidence_backed_confidence_steps() {
    let summary = super::super::commands::todo_confidence_summary(&[crate::todo::TodoItem {
        status: "completed".to_string(),
        priority: "high".to_string(),
        confidence: Some(crate::todo::ConfidenceState::Verified),
        completion_confidence: Some(crate::todo::ConfidenceState::Verified),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        confidence_history: vec![
            crate::todo::ConfidenceState::Speculative,
            crate::todo::ConfidenceState::Plausible,
            crate::todo::ConfidenceState::Validated,
            crate::todo::ConfidenceState::Verified,
        ],
        ..Default::default()
    }]);

    assert_eq!(
        summary.completion_average,
        Some(crate::todo::ConfidenceState::Verified)
    );
    assert!(!summary.completion_confidence_needs_validation);
    assert!(!summary.confidence_spike_detected);
    assert!(!summary.needs_more_work);
}

#[test]
fn test_finish_turn_challenges_confidence_spike_once() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Validate provider result".to_string(),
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
        .expect("save todos");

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

        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages.len(), 1);
        assert!(
            app.queued_messages[0]
                .starts_with(crate::todo::TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        );
        assert!(
            app.display_messages()
                .iter()
                .any(|msg| { msg.content.contains("Double-checking confidence jumps") })
        );

        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(app.pending_queued_dispatch);
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );

        // Finishing the synthetic final-response turn must not challenge the
        // same unchanged confidence history again.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
        assert_eq!(
            app.display_messages()
                .iter()
                .filter(|message| message.content.contains("All todos done"))
                .count(),
            0
        );
    });
}

#[test]
fn test_todo_confidence_summary_hidden_queue_is_not_user_prompt() {
    let summary =
        "All todos are done. Todo confidence summary:\n- Weighted completion confidence: 94%."
            .to_string();

    let (user_messages, reminder, display_system_messages) =
        super::super::helpers::partition_queued_messages(Vec::new(), vec![summary.clone()]);

    assert!(user_messages.is_empty());
    assert!(display_system_messages.is_empty());
    assert_eq!(reminder.as_deref(), Some(summary.as_str()));
}

#[test]
fn test_finish_turn_without_auto_poke_does_not_queue_confidence_summary() {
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
                content: "Done without poke".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: Some(crate::todo::ConfidenceState::Plausible),
                completion_confidence: Some(crate::todo::ConfidenceState::Plausible),
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.auto_poke_incomplete_todos = false;
        app.is_processing = true;
        super::super::local::finish_turn(&mut app);

        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages().is_empty());
        assert!(
            !app.display_messages()
                .iter()
                .any(|msg| msg.content.contains("confidence summary"))
        );
    });
}
