// Purpose: Check final tool footers, visible turn timing and remote poke controls.
// Invariants: Settle the visible timer on Done and leave confidence challenges and completion decisions to the daemon.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_02.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_rewind.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn test_remote_done_shows_footer_after_final_tool_result_without_trailing_text() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;
    app.auto_poke_incomplete_todos = false;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(42);
    app.processing_started = Some(Instant::now());
    app.visible_turn_started = Some(Instant::now());

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "tool_read".to_string(),
            name: "read".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolInput {
            id: None,
            delta: r#"{"file_path":"src/main.rs","start_line":1,"end_line":2}"#.to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolExec {
            id: "tool_read".to_string(),
            name: "read".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 123,
            output: 45,
            cache_read_input: None,
            cache_creation_input: None,
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolDone {
            id: "tool_read".to_string(),
            name: "read".to_string(),
            output: "1 fn main() {}".to_string(),
            error: None,
        },
        &mut remote,
    );

    let needs_redraw =
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);

    assert!(
        needs_redraw,
        "remote Done must redraw after finalizing the response"
    );

    let footers: Vec<&DisplayMessage> = app
        .display_messages()
        .iter()
        .filter(|msg| msg.role == "meta")
        .collect();
    assert!(
        footers.iter().any(|msg| msg.content.contains("↑123 ↓45")),
        "footer not found"
    );
}

#[test]
fn test_remote_done_settles_visible_timer_without_client_poke() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Continue working".to_string(),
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

        let started = Instant::now() - Duration::from_secs(90);
        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);
        app.visible_turn_started = Some(started);

        let needs_redraw =
            app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);

        assert!(needs_redraw);
        assert!(!app.pending_queued_dispatch);

        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));

        assert!(app.visible_turn_started.is_none());
        assert!(!app.is_processing);
        assert!(app.current_message_id.is_none());
        assert!(
            !app.display_messages()
                .iter()
                .any(|msg| { msg.role == "user" && msg.content.contains("Keep working on them.") })
        );
    });
}

#[test]
fn test_remote_done_leaves_confidence_spike_challenge_to_daemon() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Finished work".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: Some(crate::todo::ConfidenceState::Speculative),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![
                    crate::todo::ConfidenceState::Speculative,
                    crate::todo::ConfidenceState::Verified,
                ],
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
        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);
        assert!(app.auto_poke_incomplete_todos);
        assert!(!app.todo_confidence_spike_challenged);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
    });
}

#[test]
fn test_remote_done_leaves_completion_confidence_gate_to_daemon() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Needs validation".to_string(),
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
        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);
        assert!(app.auto_poke_incomplete_todos);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
    });
}

#[test]
fn test_remote_poke_status_and_off_update_state() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Continue working".to_string(),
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

        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);
        app.pending_queued_dispatch = true;
        app.queued_messages
            .push(super::commands::build_poke_message(
                &super::commands::incomplete_poke_todos(&app),
            ));

        app.input = "/poke status".to_string();
        app.cursor_pos = app.input.len();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .expect("/poke status should succeed remotely");
        assert_eq!(app.status_notice(), Some("Requested remote poke".into()));
        assert!(app.auto_poke_incomplete_todos);

        app.input = "/poke off".to_string();
        app.cursor_pos = app.input.len();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .expect("/poke off should succeed remotely");

        // State changes only when the daemon acknowledges its control.
        assert!(app.auto_poke_incomplete_todos);
        assert_eq!(app.status_notice(), Some("Requested remote poke".into()));
        app.handle_server_event(
            crate::protocol::ServerEvent::RuntimeCommandResult {
                id: 2,
                command: "poke".into(),
                data: serde_json::json!({"poke_enabled": false}),
                message: "Auto-poke disabled by daemon".into(),
            },
            &mut remote,
        );
        assert!(!app.auto_poke_incomplete_todos);
    });
}

#[path = "remote_rewind.rs"]
mod remote_rewind;

#[test]
fn test_remote_done_does_not_challenge_moderate_or_unrecorded_confidence_jumps() {
    use crate::todo::ConfidenceState;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        for (planning, completion, history) in [
            (
                ConfidenceState::Plausible,
                ConfidenceState::Verified,
                vec![ConfidenceState::Plausible, ConfidenceState::Verified],
            ),
            (
                ConfidenceState::Speculative,
                ConfidenceState::Validated,
                vec![ConfidenceState::Speculative, ConfidenceState::Validated],
            ),
            // Legacy planning/completion disagreement is not a recorded jump.
            (
                ConfidenceState::Speculative,
                ConfidenceState::Verified,
                vec![],
            ),
            (
                ConfidenceState::Speculative,
                ConfidenceState::Verified,
                vec![ConfidenceState::Verified],
            ),
            // Stale history must end at the current completion confidence.
            (
                ConfidenceState::Speculative,
                ConfidenceState::Validated,
                vec![ConfidenceState::Speculative, ConfidenceState::Verified],
            ),
        ] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.auto_poke_incomplete_todos = true;
            app.auto_poke_default_on = false;
            crate::todo::save_todos(
                &app.session.id,
                &[crate::todo::TodoItem {
                    id: "validated-result".into(),
                    content: "Validate the requested result".into(),
                    status: "completed".into(),
                    confidence: Some(planning),
                    completion_confidence: Some(completion),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                    confidence_history: history,
                    ..Default::default()
                }],
            )
            .unwrap();
            // Missing goal metadata is not unfinished ownership work either.
            crate::todo::save_goals(&app.session.id, &[]).unwrap();
            for id in 42..44 {
                app.is_processing = true;
                app.status = ProcessingStatus::Streaming;
                app.current_message_id = Some(id);
                app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote);
                assert!(!app.todo_confidence_spike_challenged);
                assert!(app.queued_messages.is_empty());
                assert!(!app.pending_queued_dispatch);
                app.queued_messages.clear();
                app.pending_queued_dispatch = false;
            }
            assert!(app.auto_poke_incomplete_todos);
            assert!(app.hidden_queued_system_messages.is_empty());
            assert!(
                !app.display_messages()
                    .iter()
                    .any(|message| message.content.contains("Double-checking confidence jumps"))
            );
        }
    });
}
