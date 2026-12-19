// Purpose: Check import confirmation, cancellation, failure, success and pasted picker choices.
// Invariants: No export starts before consent and cancelled imports do not enter OAuth cleanup.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
#[test]
fn ssh_import_requires_explicit_consent_before_any_task_and_masks_private_input() {
    with_app(|app| {
        for provider in ["openai", "claude"] {
            assert!(app.handle_ssh_login_command(&format!("/login --import-local {provider}")));
            let login = app.remote_login.as_ref().unwrap();
            assert!(login.phase == Phase::ImportConsent);
            assert!(login.operation == Some(Operation::Import));
            assert!(login.task.is_none());
            assert_eq!(login.provider, provider);
            assert!(matches!(app.pending_login, Some(PendingLogin::Remote)));
            assert!(app.login_picker_overlay.is_none());
            let warning = &app.display_messages().last().unwrap().content;
            for required in [
                "test-remote",
                provider,
                "usable credentials",
                "selected active local account",
                "token refresh conflicts",
                "one-time copy",
                "no sync",
                "will not be overwritten",
                "No local credentials have been read or exported",
                "Choose Yes and press Enter",
            ] {
                assert!(warning.contains(required), "{required}");
            }
            for rejected in ["CONFIRM", "confirm extra", "private-not-a-confirmation"] {
                app.handle_paste(rejected.into());
                if !rejected.is_empty() {
                    assert_eq!(app.input, "[hidden login input]");
                }
                assert!(app.pasted_contents.is_empty());
                assert!(
                    !serde_json::to_string(&app.create_debug_snapshot())
                        .unwrap()
                        .contains("private-not-a-confirmation")
                );
                app.handle_ssh_login_key(KeyCode::Enter, KeyModifiers::NONE, None);
                let login = app.remote_login.as_ref().unwrap();
                assert!(login.phase == Phase::ImportConsent);
                assert!(login.task.is_none());
                assert!(!app.pending_turn);
                assert!(app.queued_messages.is_empty());
            }
            app.handle_ssh_login_key(KeyCode::Esc, KeyModifiers::NONE, None);
            assert!(app.remote_login.is_none());
            assert!(app.pending_login.is_none());
            assert_eq!(
                app.display_messages().last().unwrap().content,
                "SSH credential import cancelled. No local credentials were read or copied."
            );
        }
    });
}

#[test]
fn ssh_import_all_consent_cancel_paths_are_local_and_quit_is_preserved() {
    with_app(|app| {
        for cancel in ["/cancel", "/stop", "cancel", "/quit", "/exit"] {
            app.should_quit = false;
            app.handle_ssh_login_command("/login --import-local openai");
            app.handle_paste(cancel.into());
            app.handle_ssh_login_key(KeyCode::Enter, KeyModifiers::NONE, None);
            assert!(app.remote_login.is_none());
            assert!(app.pending_login.is_none());
            assert_eq!(app.should_quit, matches!(cancel, "/quit" | "/exit"));
            assert!(app.input.is_empty());
            assert!(app.pasted_contents.is_empty());
        }
        app.handle_ssh_login_command("/login --import-local claude");
        app.handle_ssh_login_key(KeyCode::Char('c'), KeyModifiers::CONTROL, None);
        assert!(app.remote_login.is_none());
    });
}

#[test]
fn ssh_import_invalid_syntax_never_starts_auth_or_confirmation() {
    with_app(|app| {
        for command in [
            "/login --import-local copilot",
            "/login --import-local openai confirm",
            "/login --import-local --all",
            "/login openai --import-local",
        ] {
            assert!(app.handle_ssh_login_command(command));
            assert!(app.remote_login.is_none());
            assert!(app.pending_login.is_none());
            assert!(app.login_picker_overlay.is_none());
        }
    });
}

#[test]
fn ssh_import_confirm_without_runtime_does_not_export_or_spawn() {
    with_app(|app| {
        assert!(tokio::runtime::Handle::try_current().is_err());
        app.handle_ssh_login_command("/login --import-local openai");
        app.handle_paste("confirm".into());
        app.handle_ssh_login_key(KeyCode::Enter, KeyModifiers::NONE, None);
        assert!(app.remote_login.is_none());
        assert!(app.pending_login.is_none());
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains("No local credentials were accessed")
        );
    });
}

#[test]
fn ssh_import_success_refreshes_attached_remote_daemon_and_catalog() {
    with_app(|app| {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            for provider in ["openai", "claude"] {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                let peer = remote.take_dummy_peer().unwrap();
                let (reader, _) = peer.into_split();
                let mut reader = BufReader::new(reader);
                app.handle_ssh_login_command(&format!("/login --import-local {provider}"));
                let login = app.remote_login.as_mut().unwrap();
                // Synthetic result injection: never confirm/export the user's credentials.
                login.phase = Phase::Completing;
                login.task = Some(Task::ready(Ok(Reply::Imported)));
                assert!(app.poll_ssh_login(&mut remote).await);
                assert!(app.remote_login.is_none());
                assert!(app.pending_login.is_none());
                for expected in ["notify_auth_changed", "get_model_catalog"] {
                    let mut line = String::new();
                    tokio::time::timeout(
                        std::time::Duration::from_secs(1),
                        reader.read_line(&mut line),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                    let value: serde_json::Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(value["type"], expected);
                    if expected == "notify_auth_changed" {
                        assert_eq!(value["provider"], provider);
                    }
                }
                assert!(
                    app.display_messages()
                        .last()
                        .unwrap()
                        .content
                        .contains(&format!(
                            "SSH login: {provider} imported on the remote host."
                        ))
                );
            }
        });
    });
}

#[test]
fn ssh_import_failure_or_cancel_never_enters_oauth_retry_or_cleanup() {
    with_app(|app| {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            for cancelled in [false, true] {
                app.handle_ssh_login_command("/login --import-local openai");
                let login = app.remote_login.as_mut().unwrap();
                login.phase = if cancelled {
                    Phase::Cancelling
                } else {
                    Phase::Completing
                };
                login.task = Some(Task::ready(Err("static import failure")));
                assert!(app.poll_ssh_login(&mut remote).await);
                assert!(app.remote_login.is_none());
                assert!(app.pending_login.is_none());
                let message = &app.display_messages().last().unwrap().content;
                assert!(!message.contains("Paste a fresh completion"));
                assert!(!message.contains("Pending authorization was removed"));
                assert!(message.contains(if cancelled {
                    "stopped locally"
                } else {
                    "No automatic retry or sync"
                }));
            }
        });
    });
}

#[test]
fn ssh_inline_import_selection_requires_consent_and_cancel_reads_nothing() {
    with_app(|app| {
        for (row, provider) in [(0, "openai"), (1, "claude")] {
            app.handle_ssh_login_command("/login");
            for _ in 0..crate::provider_catalog::tui_login_providers().len() + row {
                app.handle_ssh_login_key(KeyCode::Down, KeyModifiers::NONE, None);
            }
            app.handle_ssh_login_key(KeyCode::Enter, KeyModifiers::NONE, None);
            let login = app.remote_login.as_ref().unwrap();
            assert_eq!(login.provider, provider);
            assert!(login.phase == Phase::ImportConsent);
            assert!(login.task.is_none());
            let decision = app.inline_interactive_state.as_ref().unwrap();
            assert_eq!(decision.entries.len(), 2);
            assert!(matches!(
                decision.entries[decision.selected].action,
                crate::tui::PickerAction::RemoteImportDecision { accept: false }
            ));
            assert!(
                app.display_messages()
                    .last()
                    .unwrap()
                    .content
                    .contains("Choose Yes and press Enter")
            );
            app.handle_ssh_login_key(KeyCode::Esc, KeyModifiers::NONE, None);
            assert!(app.remote_login.is_none());
        }
    });
}

#[test]
fn ssh_inline_import_short_command_lists_only_supported_imports() {
    with_app(|app| {
        app.handle_ssh_login_command("/login --import-local");
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert_eq!(picker.entries.len(), 2);
        assert!(picker.entries.iter().all(|entry| matches!(
            entry.action,
            crate::tui::PickerAction::RemoteLogin { import: true, .. }
        )));
        app.cancel_ssh_login();
    });
}

#[test]
fn ssh_picker_paste_selects_visible_import_action_not_browser_login() {
    with_app(|app| {
        for command in ["/login", "/login --import-local"] {
            for provider in ["openai", "claude"] {
                app.handle_ssh_login_command(command);
                let query = if command == "/login" {
                    format!("import local {provider}")
                } else {
                    provider.to_string()
                };
                app.handle_paste(query.clone());
                assert!(app.remote_login.as_ref().unwrap().input.is_empty());
                assert!(app.input.is_empty());
                assert!(app.pasted_contents.is_empty());
                assert_eq!(app.inline_interactive_state.as_ref().unwrap().filter, query);
                app.handle_ssh_login_key(KeyCode::Enter, KeyModifiers::NONE, None);
                let login = app.remote_login.as_ref().unwrap();
                assert!(login.phase == Phase::ImportConsent);
                assert!(login.operation == Some(Operation::Import));
                assert_eq!(login.provider, provider);
                assert!(login.task.is_none());
                app.cancel_ssh_login();
            }
        }
    });
}
