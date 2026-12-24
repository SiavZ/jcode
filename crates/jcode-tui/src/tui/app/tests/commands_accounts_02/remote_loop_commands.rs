// Purpose: Check remote and SSH /refactor and /improve before the first save, on stop and after a disconnect.
// Invariants: A failed command keeps the earlier mode, the draft and the running turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_loop_commands.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
#[test]
fn remote_refactor_and_improve_start_before_first_session_save() {
    use crate::protocol::ServerEvent;
    use crate::session::{Session, session_exists};
    use tokio::io::AsyncBufReadExt;

    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        for (command, mode, prompt) in [
            (
                "/refactor",
                ImproveMode::RefactorRun,
                "entering refactor mode",
            ),
            (
                "/refactor plan parsing",
                ImproveMode::RefactorPlan,
                "entering refactor planning mode",
            ),
            (
                "/improve",
                ImproveMode::ImproveRun,
                "entering improvement mode",
            ),
        ] {
            let mut app = create_test_app();
            app.is_remote = true;
            let mut daemon = Session::create(None, None);
            let before_attach = mode == ImproveMode::RefactorPlan;
            if !before_attach {
                app.remote_session_id = Some(daemon.id.clone());
            }
            app.input = command.into();
            app.cursor_pos = app.input.len();
            assert!(!session_exists(&daemon.id));

            let expected = Some(super::commands::session_improve_mode_for(mode));
            rt.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                remote.mark_history_loaded();
                let mut peer = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
                app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote)
                    .await
                    .expect("an unsaved session must not terminate the TUI");
                let mut line = String::new();
                tokio::time::timeout(std::time::Duration::from_secs(2), peer.read_line(&mut line))
                    .await
                    .expect("expected a loop prompt")
                    .unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], "message");
                let content = request["content"].as_str().unwrap();
                assert!(content.contains(prompt));
                assert!(!app.should_quit);
                assert!(app.is_processing());
                assert_eq!(app.improve_mode, Some(mode));
                assert_eq!(app.session.improve_mode, expected);
                assert!(
                    !session_exists(&daemon.id),
                    "only the daemon creates the transcript"
                );

                if before_attach {
                    app.bind_remote_session(&daemon.id);
                }
                daemon.add_message(
                    Role::User,
                    vec![ContentBlock::Text {
                        text: content.to_string(),
                        cache_control: None,
                    }],
                );
                daemon.save().unwrap();
                let terminal = if mode == ImproveMode::RefactorPlan {
                    ServerEvent::Interrupted
                } else {
                    ServerEvent::Done {
                        id: request["id"].as_u64().unwrap(),
                    }
                };
                app.handle_server_event(terminal, &mut remote);
            });
            let saved = Session::load(&daemon.id).unwrap();
            assert_eq!(saved.improve_mode, expected);
            assert_eq!(saved.messages.len(), 1);
            assert!(app.pending_improve_mode_session.is_none());
        }
    });
}

#[test]
fn remote_refactor_stop_waits_for_the_daemons_latest_transcript() {
    use crate::protocol::ServerEvent;
    use crate::session::{Session, SessionImproveMode};

    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut daemon = Session::create(None, None);
        daemon.improve_mode = Some(SessionImproveMode::RefactorRun);
        daemon.save_prepared().unwrap();
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_session_id = Some(daemon.id.clone());
        app.session.improve_mode = daemon.improve_mode;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        app.input = "/refactor stop".into();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
            .unwrap();
        let id = app.current_message_id.unwrap();
        assert!(app.session.improve_mode.is_none());
        app.handle_server_event(ServerEvent::Done { id: id + 1 }, &mut remote);
        assert_eq!(
            Session::load(&daemon.id).unwrap().improve_mode,
            daemon.improve_mode
        );

        daemon.add_message(
            Role::Assistant,
            vec![ContentBlock::Text {
                text: "Stopped at a safe point".into(),
                cache_control: None,
            }],
        );
        daemon.save().unwrap();
        app.handle_server_event(ServerEvent::Done { id }, &mut remote);
        let saved = Session::load(&daemon.id).unwrap();
        assert!(saved.improve_mode.is_none());
        assert_eq!(saved.messages.len(), daemon.messages.len());
        assert!(app.pending_improve_mode_session.is_none());
    });
}

#[test]
fn remote_refactor_does_not_save_pending_mode_to_a_different_session() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.remote_session_id = Some("session_first".into());
        app.input = "/refactor".into();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
            .unwrap();
        assert_eq!(
            app.pending_improve_mode_session.as_deref(),
            Some("session_first")
        );

        let mut other = crate::session::Session::create(None, None);
        other.save_prepared().unwrap();
        app.bind_remote_session(&other.id);
        app.handle_server_event(crate::protocol::ServerEvent::Interrupted, &mut remote);
        assert!(app.pending_improve_mode_session.is_none());
        assert_eq!(
            crate::session::Session::load(&other.id)
                .unwrap()
                .improve_mode,
            None
        );
    });
}

#[test]
fn remote_refactor_reports_unreadable_metadata_without_exiting() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.remote_session_id = Some("session_unreadable".into());
        let path = crate::session::session_path("session_unreadable").unwrap();
        std::fs::create_dir_all(&path).unwrap();
        app.input = "/refactor".into();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
            .unwrap();
        assert!(!app.should_quit);
        assert!(app.is_processing());
        let id = app.current_message_id.unwrap();
        app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote);
        assert!(!app.should_quit);
        assert!(app.pending_improve_mode_session.is_none());
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("Could not save the loop mode"))
        );
    });
}

#[test]
fn remote_refactor_disconnected_enter_preserves_command_and_turn() {
    use tokio::io::AsyncBufReadExt;

    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for busy in [true, false] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.remote_session_id = Some("session_disconnected".into());
            app.is_processing = busy;
            app.current_message_id = busy.then_some(7);
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            drop(remote.take_dummy_peer());
            let command = "/refactor plan parsing";
            app.input = if busy {
                app.pasted_contents.push("parsing".into());
                "/refactor plan [pasted 1 line]".into()
            } else {
                command.into()
            };
            app.cursor_pos = app.input.len();
            let draft = app.input.clone();
            rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
                .expect("a failed loop request must not exit the client");

            assert!(!app.should_quit);
            // The raw draft returns with its paste slots, not the expansion.
            assert_eq!(app.input, draft);
            assert_eq!(app.cursor_pos, draft.len());
            assert_eq!(app.is_processing, busy);
            assert_eq!(app.current_message_id, busy.then_some(7));
            assert!(app.queued_messages.is_empty());
            assert!(app.improve_mode.is_none());
            assert!(app.session.improve_mode.is_none());
            assert!(app.pending_improve_mode_session.is_none());
            assert!(
                app.display_messages()
                    .iter()
                    .any(|message| message.content.contains("Failed to send /refactor"))
            );
            assert!(
                !app.display_messages()
                    .iter()
                    .any(|m| m.content.to_lowercase().contains("starting refactor plan"))
            );

            // Press Enter again on a healthy connection, without retyping.
            let mut online = crate::tui::backend::RemoteConnection::dummy();
            online.mark_history_loaded();
            let mut peer = tokio::io::BufReader::new(online.take_dummy_peer().unwrap());
            let mut line = String::new();
            rt.block_on(async {
                app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut online)
                    .await
                    .unwrap();
                tokio::time::timeout(std::time::Duration::from_secs(2), peer.read_line(&mut line))
                    .await
                    .expect("the restored command must be retryable")
                    .unwrap();
            });
            assert!(app.input.is_empty());
            assert_eq!(app.improve_mode, Some(ImproveMode::RefactorPlan));
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            let prompt = if busy {
                assert_eq!(request["type"], "cancel");
                assert_eq!(app.current_message_id, Some(7));
                assert_eq!(app.queued_messages.len(), 1);
                app.queued_messages[0].as_str()
            } else {
                assert_eq!(request["type"], "message");
                assert!(app.queued_messages.is_empty());
                request["content"].as_str().unwrap()
            };
            assert!(prompt.contains("entering refactor planning mode"));
            assert!(prompt.contains("Focus area: parsing"));
        }
    });
}

#[test]
fn remote_refactor_and_improve_failed_commands_keep_previous_mode() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (command, mode) in [
            ("/refactor resume", ImproveMode::RefactorPlan),
            ("/refactor stop", ImproveMode::RefactorRun),
            ("/improve", ImproveMode::RefactorRun),
            ("/improve resume", ImproveMode::ImprovePlan),
            ("/improve stop", ImproveMode::ImproveRun),
        ] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.remote_session_id = Some("session_disconnected".into());
            app.improve_mode = Some(mode);
            let saved = Some(super::commands::session_improve_mode_for(mode));
            app.session.improve_mode = saved;
            app.pending_improve_mode_session = app.remote_session_id.clone();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            drop(remote.take_dummy_peer());
            for busy in [true, false] {
                app.is_processing = busy;
                app.input = command.into();
                app.cursor_pos = app.input.len();
                rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
                    .unwrap();
                assert_eq!(app.input, command);
                assert_eq!(app.is_processing, busy);
                assert!(app.queued_messages.is_empty());
                assert_eq!(app.improve_mode, Some(mode));
                assert_eq!(app.session.improve_mode, saved);
                assert_eq!(app.pending_improve_mode_session, app.remote_session_id);
            }
        }
    });
}

#[test]
fn ssh_refactor_disconnected_enter_restores_draft() {
    with_ssh_remote_test_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        drop(remote.take_dummy_peer());
        app.input = "/refactor status".into();
        app.cursor_pos = app.input.len();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote))
            .unwrap();
        assert!(!app.should_quit);
        assert_eq!(app.input, "/refactor status");
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("Failed to send /refactor"))
        );
    });
}
