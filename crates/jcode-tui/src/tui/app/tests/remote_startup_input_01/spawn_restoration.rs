// Purpose: Check restored judge launches, transcript hydration, swarm cards and subagent suggestions.
// Invariants: Keep hidden judge input pending until history arrives and avoid retaining duplicate session transcripts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/prompts.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_new_for_remote_restores_spawn_startup_hints_and_dispatch_state() {
    with_temp_jcode_home(|| {
        let session_id = "session_spawn_child";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("spawn child".to_string()),
        );
        session.save().expect("save spawned child session");

        super::super::App::save_startup_message_for_session(
            session_id,
            super::super::commands::build_autojudge_startup_message("session_parent_123"),
        );

        let mut app = App::new_for_remote(Some(session_id.to_string()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        assert!(!app.pending_queued_dispatch);
        assert!(!app.is_processing());
        assert!(app.processing_started.is_none());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Idle
        ));
        assert_eq!(
            app.status_notice(),
            Some("Restored queued follow-up after reload".to_string())
        );
        assert_eq!(app.hidden_queued_system_messages.len(), 1);

        let startup_banner = app
            .display_messages()
            .last()
            .expect("spawned session should show startup banner");
        assert_eq!(startup_banner.role, "system");
        assert_eq!(startup_banner.title.as_deref(), Some("Autojudge"));
        assert!(startup_banner.content.contains("analysis-only"));
        assert!(
            startup_banner
                .content
                .contains("send exactly one DM back telling the parent either to `CONTINUE:`")
        );
        assert!(startup_banner.content.contains("user-visible mirror"));
        assert!(startup_banner.content.contains("session_parent_123"));

        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        assert_eq!(app.hidden_queued_system_messages.len(), 1);
        assert!(!app.is_processing());

        remote.mark_history_loaded();
        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));

        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(app.is_processing());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Sending
        ));
        assert!(app.current_message_id.is_some());
    });
}

#[test]
fn test_remote_startup_done_event_does_not_cancel_pending_judge_launch() {
    with_temp_jcode_home(|| {
        let session_id = "session_judge_startup_done_guard";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("judge child".to_string()),
        );
        session.save().expect("save judge child session");

        super::super::App::save_startup_message_for_session(
            session_id,
            super::super::commands::build_judge_startup_message("session_parent_guard"),
        );

        let mut app = App::new_for_remote(Some(session_id.to_string()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        assert!(!app.pending_queued_dispatch);
        assert!(!app.is_processing());
        assert_eq!(app.current_message_id, None);
        assert_eq!(app.hidden_queued_system_messages.len(), 1);

        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);

        assert!(!app.pending_queued_dispatch);
        assert!(!app.is_processing());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Idle
        ));
        assert_eq!(app.current_message_id, None);
        assert_eq!(app.hidden_queued_system_messages.len(), 1);

        remote.mark_history_loaded();
        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));

        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(app.is_processing());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Sending
        ));
        assert!(app.current_message_id.is_some());
    });
}

#[test]
fn test_remote_startup_judge_hidden_prompt_dispatches_once_history_is_loaded() {
    with_temp_jcode_home(|| {
        let session_id = "session_judge_startup_dispatch";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("judge child".to_string()),
        );
        session.save().expect("save judge child session");

        super::super::App::save_startup_message_for_session(
            session_id,
            super::super::commands::build_judge_startup_message("session_parent_dispatch"),
        );

        let mut app = App::new_for_remote(Some(session_id.to_string()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        assert!(!app.pending_queued_dispatch);
        assert!(!app.is_processing());
        assert_eq!(app.current_message_id, None);

        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        assert_eq!(app.hidden_queued_system_messages.len(), 1);
        assert!(!app.is_processing());

        remote.mark_history_loaded();
        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));

        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(app.is_processing());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Sending
        ));
        assert!(app.current_message_id.is_some());
    });
}

#[test]
fn test_new_for_remote_fresh_spawn_restores_local_transcript() {
    with_temp_jcode_home(|| {
        let session_id = "session_spawn_fresh_skip";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("spawn fresh".to_string()),
        );
        session.model = Some("gpt-5.4".to_string());
        session.append_stored_message(crate::session::StoredMessage {
            id: "msg_spawn_fresh_skip".to_string(),
            role: crate::message::Role::Assistant,
            content: vec![crate::message::ContentBlock::Text {
                text: "persisted transcript should be restored locally".to_string(),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
        session.save().expect("save spawned child session");

        super::super::App::save_startup_message_for_session(
            session_id,
            super::super::commands::build_autojudge_startup_message("session_parent_123"),
        );

        let mut app = App::new_for_remote_with_options(Some(session_id.to_string()), true);

        assert_eq!(crate::tui::TuiState::provider_model(&app), "gpt-5.4");
        assert!(!app.pending_queued_dispatch);
        assert!(!app.is_processing());
        assert_eq!(app.hidden_queued_system_messages.len(), 1);
        assert_eq!(app.display_messages().len(), 2);
        assert!(
            app.display_messages().iter().any(|message| message
                .content
                .contains("persisted transcript should be restored locally")),
            "fresh-spawn resumes should render persisted parent transcript immediately"
        );
        let startup_banner = app.display_messages().last().expect("startup banner");
        assert_eq!(startup_banner.role, "system");
        assert_eq!(startup_banner.title.as_deref(), Some("Autojudge"));

        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        assert_eq!(app.hidden_queued_system_messages.len(), 1);
        assert!(!app.is_processing());

        remote.mark_history_loaded();
        rt.block_on(super::super::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        assert!(app.hidden_queued_system_messages.is_empty());
        assert!(app.is_processing());
        assert!(app.current_message_id.is_some());
    });
}

#[test]
fn test_new_for_remote_restores_display_history_without_retaining_session_transcript() {
    with_temp_jcode_home(|| {
        let session_id = "session_remote_restore_lightweight";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("remote resume".to_string()),
        );
        session.model = Some("gpt-5.4".to_string());
        session.append_stored_message(crate::session::StoredMessage {
            id: "msg_remote_restore_1".to_string(),
            role: crate::message::Role::Assistant,
            content: vec![crate::message::ContentBlock::Text {
                text: "persisted transcript should render once".to_string(),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
        session.save().expect("save remote restore session");

        let app = App::new_for_remote_with_options(Some(session_id.to_string()), false);

        assert_eq!(crate::tui::TuiState::provider_model(&app), "gpt-5.4");
        assert_eq!(app.display_messages().len(), 1);
        assert_eq!(
            app.display_messages()[0].content,
            "persisted transcript should render once"
        );
        assert!(app.session.messages.is_empty());
        assert!(app.session.compaction.is_none());
    });
}

#[test]
fn test_remote_startup_restores_swarm_delivery_as_compact_card() {
    with_temp_jcode_home(|| {
        let session_id = "session_remote_restore_swarm_delivery";
        let mut session =
            crate::session::Session::create_with_id(session_id.to_string(), None, None);
        let body = "Detailed implementation report. ".repeat(40);
        session.append_stored_message(crate::session::StoredMessage {
            id: "msg_restored_dm".to_string(),
            role: crate::message::Role::User,
            content: vec![crate::message::ContentBlock::Text {
                text: format!("DM from hatchling: {body}"),
                cache_control: None,
            }]
            .into(),
            display_role: Some(crate::session::StoredDisplayRole::System),
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
        session.save_prepared().expect("save persisted DM");

        let _env_guard = EnvRestoreGuard::capture(["JCODE_RELOAD_FAST_START"]);
        crate::env::remove_var("JCODE_RELOAD_FAST_START");
        let loaded = crate::session::Session::load_for_remote_startup(session_id)
            .expect("load persisted DM");
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(crate::session::render_messages(&loaded).len(), 1);
        let app = App::new_for_remote_with_options(Some(session_id.to_string()), false);
        let message = app.display_messages().first().expect("restored DM");
        assert_eq!(message.role, "swarm");
        assert_eq!(message.title.as_deref(), Some("DM from hatchling"));
        assert_eq!(
            crate::tui::app::remote_notifications::swarm_display_full_body(&message.content),
            body.trim()
        );
        let lines =
            crate::tui::ui::render_swarm_message(message, 100, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 1, "restored DM must stay collapsed");
    });
}

#[test]
fn test_restore_session_restores_local_judge_processing_state() {
    with_temp_jcode_home(|| {
        let session_id = "session_local_judge_child";
        let mut session = crate::session::Session::create_with_id(
            session_id.to_string(),
            None,
            Some("judge".to_string()),
        );
        session.save().expect("save child session");

        super::super::App::save_startup_message_for_session(
            session_id,
            super::super::commands::build_judge_startup_message("session_parent_local"),
        );

        let mut app = create_test_app();
        app.restore_session(session_id);

        assert!(app.is_processing());
        assert!(app.pending_turn);
        assert!(app.processing_started.is_some());
        assert!(matches!(
            crate::tui::TuiState::status(&app),
            ProcessingStatus::Sending
        ));
        assert_eq!(app.status_notice(), Some("Judge starting".to_string()));
        assert_eq!(app.hidden_queued_system_messages.len(), 1);

        let startup_banner = app
            .display_messages()
            .iter()
            .find(|msg| msg.title.as_deref() == Some("Judge"))
            .expect("judge restore should show startup banner");
        assert!(startup_banner.content.contains("session_parent_local"));
        assert!(startup_banner.content.contains("user-visible mirror"));
    });
}

#[test]
fn test_subagent_command_suggestions_include_manual_launch_and_model_policy() {
    let app = create_test_app();

    let subagent = app.get_suggestions_for("/subagent");
    assert!(subagent.iter().any(|(cmd, _)| cmd == "/subagent "));

    let model = app.get_suggestions_for("/subagent-model ");
    assert!(
        model
            .iter()
            .any(|(cmd, _)| cmd == "/subagent-model inherit")
    );

    let review = app.get_suggestions_for("/review");
    assert!(review.iter().any(|(cmd, _)| cmd == "/review"));

    let judge = app.get_suggestions_for("/judge");
    assert!(judge.iter().any(|(cmd, _)| cmd == "/judge"));

    let autojudge = app.get_suggestions_for("/autojudge");
    assert!(autojudge.iter().any(|(cmd, _)| cmd == "/autojudge status"));
}
