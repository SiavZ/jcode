// Purpose: Exercise local daemon and SSH account pickers, previews and switch requests.
// Invariants: Preview leaves the active account unchanged. Remote switches preserve drafts and use host inventory.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/account_acknowledgements.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_live_identity.rs
fn remote_account_fixture(label: &str) -> crate::protocol::AccountUsageSnapshot {
    crate::protocol::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: label.into(),
        email: None,
        exhausted: false,
        primary_label: None,
        five_hour_ratio: None,
        secondary_label: None,
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: None,
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    }
}

#[test]
fn test_account_hotkeys_connected_remote_queue_switch_and_preserve_draft() {
    with_ssh_remote_test_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_oauth_account_label = Some("first".into());
        crate::usage::set_remote_account_usage(
            Vec::new(),
            vec![
                remote_account_fixture("first"),
                remote_account_fixture("second"),
            ],
        );
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for key in ['j', 'k'] {
            app.input = "keep this draft".into();
            app.cursor_pos = 4;
            runtime.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                app.handle_remote_key(
                    KeyCode::Char(key),
                    KeyModifiers::CONTROL | KeyModifiers::ALT,
                    &mut remote,
                )
                .await
                .unwrap();
            });
            assert_eq!(app.input, "keep this draft");
            assert_eq!(app.cursor_pos, 4);
            assert!(matches!(app.pending_account_picker_action.take(),
                Some(crate::tui::AccountPickerAction::Switch { provider_id, label })
                    if provider_id == "openai" && label == "second"
            ));
        }
        crate::usage::clear_remote_account_usage();
    });
}

#[test]
fn test_account_local_shared_daemon_retains_inventory_center_and_saved_defaults() {
    with_temp_jcode_home(|| {
        let _env_guard = EnvRestoreGuard::capture(["JCODE_SSH_REMOTE", "GROQ_API_KEY"]);
        crate::env::remove_var("JCODE_SSH_REMOTE");
        crate::env::set_var("GROQ_API_KEY", "shared-local-regression-key");
        crate::auth::AuthStatus::invalidate_cache();
        let mut app = create_test_app();
        app.is_remote = true;
        crate::usage::clear_remote_account_usage();
        app.open_account_picker(None);
        assert!(app.inline_interactive_state.as_ref().unwrap().entries.iter().any(|entry|
            matches!(entry.action, crate::tui::PickerAction::Login(provider) if provider.id == "groq")
        ));
        app.open_account_center(Some("openai"));
        assert!(app.account_picker_overlay.is_some());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            assert!(
                super::auth::handle_account_command_remote(
                    &mut app,
                    "/account default-model shared-local-model",
                    &mut remote
                )
                .await
                .unwrap()
            );
        });
        assert_eq!(
            crate::config::Config::load()
                .provider
                .default_model
                .as_deref(),
            Some("shared-local-model")
        );
        crate::auth::AuthStatus::invalidate_cache();
    });
}

#[test]
fn test_remote_account_picker_pending_empty_and_scoped_inventory() {
    with_ssh_remote_test_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        crate::usage::clear_remote_account_usage();
        app.open_account_picker(None);
        assert!(app.inline_interactive_state.is_none());
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains("not arrived")
        );
        crate::usage::set_remote_account_usage(Vec::new(), Vec::new());
        app.open_account_center(None);
        assert!(app.inline_interactive_state.is_none());
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains("no named OAuth")
        );
        crate::usage::set_remote_account_usage(
            vec![remote_account_fixture("remote Claude")],
            vec![remote_account_fixture("remote OpenAI")],
        );
        app.open_account_picker(Some("openai"));
        let entries = &app.inline_interactive_state.as_ref().unwrap().entries;
        assert_eq!(entries.len(), 1);
        assert!(
            matches!(&entries[0].action, crate::tui::PickerAction::Account(
            crate::tui::AccountPickerAction::Switch { provider_id, label }
        ) if provider_id == "openai" && label == "remote OpenAI")
        );
        app.open_account_picker(None);
        assert_eq!(
            app.inline_interactive_state.as_ref().unwrap().entries.len(),
            2
        );
        app.open_account_picker(Some("copilot"));
        assert!(app.inline_interactive_state.is_none());
        assert!(app.account_picker_overlay.is_none());
        crate::usage::clear_remote_account_usage();
    });
}

#[test]
fn test_remote_account_ssh_picker_keyboard_queues_host_switch() {
    with_ssh_remote_test_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        crate::usage::set_remote_account_usage(
            Vec::new(),
            vec![remote_account_fixture("ssh-only")],
        );
        app.input = "/accounts".into();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote)
                .await
                .unwrap();
        });
        assert!(app.inline_interactive_state.is_some());
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert!(matches!(app.pending_account_picker_action.take(),
            Some(crate::tui::AccountPickerAction::Switch { provider_id, label })
                if provider_id == "openai" && label == "ssh-only"
        ));
        // Priority keys must not save a laptop account pool for remote entries.
        app.open_account_picker(None);
        app.handle_inline_interactive_key(KeyCode::Char(']'), KeyModifiers::NONE)
            .unwrap();
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains("Nothing was changed on this computer")
        );
        crate::usage::clear_remote_account_usage();
    });
}

#[test]
fn test_remote_accounts_plural_preview_focuses_without_switching() {
    with_ssh_remote_test_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        crate::usage::set_remote_account_usage(
            Vec::new(),
            vec![remote_account_fixture("remote-only")],
        );
        for command in ["/account doctor", "/account openai doctor"] {
            app.input = command.into();
            app.sync_model_picker_preview_from_input();
            assert!(app.inline_interactive_state.is_none());
        }
        for command in ["/account", "/accounts"] {
            app.input = command.into();
            app.sync_model_picker_preview_from_input();
            assert!(app.inline_interactive_state.as_ref().unwrap().preview);
            assert!(app.activate_picker_from_preview());
            assert!(app.pending_account_picker_action.is_none());
            assert!(!app.inline_interactive_state.as_ref().unwrap().preview);
        }
        crate::usage::clear_remote_account_usage();
    });
}

#[test]
fn test_remote_account_commands_send_wire_switches_and_host_management() {
    with_ssh_remote_test_home(|| {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut app = create_test_app();
        app.is_remote = true;
        // There is deliberately no matching local credential. Switching must
        // still reach the daemon instead of trying a laptop auth mutation.
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            let peer = remote.take_dummy_peer().unwrap();
            let (reader, _) = peer.into_split();
            let mut reader = BufReader::new(reader);
            for (provider, expected) in [
                ("claude", "set_session_account"),
                ("openai", "set_session_account"),
            ] {
                assert!(
                    super::auth::handle_account_command_remote(
                        &mut app,
                        &format!("/accounts {provider} switch remote-only"),
                        &mut remote,
                    )
                    .await
                    .unwrap()
                );
                let mut line = String::new();
                tokio::time::timeout(
                    std::time::Duration::from_secs(1),
                    reader.read_line(&mut line),
                )
                .await
                .unwrap()
                .unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], expected);
                assert_eq!(request["label"], "remote-only");
            }
            for (command, args) in [
                ("/account doctor", vec!["doctor"]),
                ("/account openai settings", vec!["settings", "openai"]),
                (
                    "/account openai remove remote-only",
                    vec!["remove", "openai", "remote-only"],
                ),
                (
                    "/account default-model remote-model",
                    vec!["default-model", "remote-model"],
                ),
                (
                    "/account openai transport https",
                    vec!["openai", "transport", "https"],
                ),
            ] {
                assert!(
                    super::auth::handle_account_command_remote(&mut app, command, &mut remote)
                        .await
                        .unwrap()
                );
                let mut line = String::new();
                tokio::time::timeout(
                    std::time::Duration::from_secs(1),
                    reader.read_line(&mut line),
                )
                .await
                .unwrap()
                .unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], "runtime_command", "{command}");
                assert_eq!(request["command"], "ssh_account", "{command}");
                assert_eq!(request["args"], serde_json::json!(args), "{command}");
                assert!(
                    app.account_picker_overlay.is_none(),
                    "no laptop management picker"
                );
            }
            assert!(
                tokio::time::timeout(
                    std::time::Duration::from_millis(30),
                    reader.read_line(&mut String::new())
                )
                .await
                .is_err()
            );
        });
    });
}

#[path = "part_01/usage_cards.rs"]
mod usage_cards;
