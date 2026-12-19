// Purpose: Exercise session login markers, manual credentials, priority changes and keyboard navigation.
// Invariants: Highlight the routed login and preserve pool membership when priorities change or reset.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: chrono [test]
// └── external: crossterm [test]
use super::*;

#[test]
fn test_account_picker_marks_routed_session_login_not_global_last_account() {
    with_temp_jcode_home(|| {
        let mut labels = Vec::new();
        for label in ["personal", "work"] {
            labels.push(
                crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
                    record_id: None,
                    label: label.into(),
                    access_token: "acc".into(),
                    refresh_token: "ref".into(),
                    id_token: None,
                    account_id: None,
                    expires_at: None,
                    email: None,
                })
                .unwrap(),
            );
        }
        crate::auth::codex::set_active_account(&labels[1]).unwrap();
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".into());
        app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
        app.remote_provider_oauth_account_label = Some(labels[0].clone());
        crate::usage::set_remote_account_usage(
            Vec::new(),
            labels
                .iter()
                .map(|label| remote_account_fixture(label))
                .collect(),
        );
        app.input = "/account openai".into();
        app.submit_input();
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let active: Vec<_> = picker
            .entries
            .iter()
            .filter(|entry| entry.is_current)
            .filter_map(|entry| entry.account_pool_key())
            .collect();
        assert_eq!(active, [format!("openai:{}", labels[0])]);
        assert_eq!(
            crate::auth::codex::active_account_label().as_deref(),
            Some(labels[1].as_str())
        );
        crate::usage::clear_remote_account_usage();
    });
}

#[test]
fn test_account_picker_includes_all_configured_credentials_even_excluded_and_manual() {
    with_temp_jcode_home(|| {
        let _env_guard = EnvRestoreGuard::capture([
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "OPENROUTER_API_KEY",
            "COPILOT_GITHUB_TOKEN",
            "GROQ_API_KEY",
        ]);
        for key in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "OPENROUTER_API_KEY"] {
            crate::env::set_var(key, "picker-test-secret-api-key");
        }
        crate::env::set_var("COPILOT_GITHUB_TOKEN", "picker-test-secret-device-token");
        crate::env::set_var("GROQ_API_KEY", "picker-test-secret-compatible-key");
        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "work".into(),
            access_token: "picker-test-secret-oauth-access".into(),
            refresh_token: "picker-test-secret-oauth-refresh".into(),
            id_token: None,
            account_id: None,
            expires_at: Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
            email: None,
        })
        .unwrap();
        crate::auth::google::save_tokens(&crate::auth::google::GoogleTokens {
            credentials: Default::default(),
            access_token: "picker-test-secret-google-access".into(),
            refresh_token: "picker-test-secret-google-refresh".into(),
            expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
            tier: crate::auth::google::GmailAccessTier::Full,
            email: None,
            services: vec![crate::auth::google::GoogleService::Gmail],
        })
        .unwrap();
        crate::auth::account_pool::AccountPool {
            members: vec![],
            excluded: vec![
                "openai-api".into(),
                "copilot".into(),
                "google".into(),
                "groq".into(),
            ],
            ..Default::default()
        }
        .save()
        .unwrap();
        crate::auth::AuthStatus::invalidate_cache();

        let mut app = create_test_app();
        app.input = "/account".to_string();
        app.submit_input();
        let picker = app.inline_interactive_state.as_ref().unwrap();
        for provider_id in [
            "openai-api",
            "anthropic-api",
            "openrouter",
            "copilot",
            "google",
            "groq",
        ] {
            let entry = picker
                .entries
                .iter()
                .find(|entry| {
                    matches!(
                        entry.action,
                        crate::tui::PickerAction::Login(provider) if provider.id == provider_id
                    )
                })
                .unwrap_or_else(|| panic!("missing configured {provider_id}"));
            assert_eq!(entry.options[0].api_method, "configured");
        }
        assert!(
            !picker
                .entries
                .iter()
                .any(|entry| entry.name == "account center")
        );
        assert!(!picker.entries.iter().any(|entry| matches!(entry.action,
            crate::tui::PickerAction::Login(provider) if provider.id == "auto-import"
        )));
        assert!(!format!("{:?}", picker.entries).contains("picker-test-secret"));
        let status = crate::auth::AuthStatus::check_fast();
        for entry in &picker.entries {
            if let crate::tui::PickerAction::Login(provider) = entry.action {
                assert!(
                    status.assessment_for_provider(provider).is_configured(),
                    "unconfigured provider {} should not be offered",
                    provider.id
                );
            }
        }
        let api_row = picker
            .entries
            .iter()
            .position(|entry| {
                matches!(entry.action,
                    crate::tui::PickerAction::Login(provider) if provider.id == "openai-api"
                )
            })
            .unwrap();
        let new_row = picker
            .entries
            .iter()
            .position(|entry| entry.name == "new Claude account")
            .unwrap();
        assert!(
            api_row < new_row,
            "credentials must precede management actions"
        );

        // A local shared-daemon client must retain its local credential
        // inventory, even though it uses the same wire client as SSH.
        app.is_remote = true;
        for (name, credential, expected) in [
            (
                "OpenAI",
                Some(jcode_provider_core::ResolvedCredential::ApiKey),
                "openai-api",
            ),
            ("Groq", None, "groq"),
        ] {
            app.remote_provider_name = Some(name.into());
            app.remote_resolved_credential = credential;
            app.open_account_picker(None);
            let picker = app.inline_interactive_state.as_ref().unwrap();
            let selected = &picker.entries[picker.selected];
            assert!(selected.is_current);
            assert!(matches!(selected.action,
                crate::tui::PickerAction::Login(provider) if provider.id == expected
            ));
        }
        app.is_remote = false;

        for (scope, expected, unexpected) in [
            ("claude", "anthropic-api", "openai-api"),
            ("openai", "openai-api", "anthropic-api"),
        ] {
            app.open_account_picker(Some(scope));
            let entries = &app.inline_interactive_state.as_ref().unwrap().entries;
            assert!(entries.iter().any(|entry| matches!(entry.action,
                crate::tui::PickerAction::Login(provider) if provider.id == expected
            )));
            assert!(!entries.iter().any(|entry| matches!(entry.action,
                crate::tui::PickerAction::Login(provider) if provider.id == unexpected
            )));
        }
    });
}

#[test]
fn test_account_priority_keys_persist_reset_and_preserve_membership() {
    with_temp_jcode_home(|| {
        let _env_guard = EnvRestoreGuard::capture(["OPENAI_API_KEY"]);
        crate::env::set_var("OPENAI_API_KEY", "test-priority-api-key");
        crate::auth::AuthStatus::invalidate_cache();
        let mut pool = crate::auth::account_pool::AccountPool {
            members: vec!["claude:work".into()],
            excluded: vec!["openai-api".into()],
            ..Default::default()
        };
        pool.set_priority("openai-api", 0);
        pool.save().unwrap();
        let mut app = create_test_app();
        app.open_account_picker(None);
        let picker = app.inline_interactive_state.as_mut().unwrap();
        let selected = picker
            .filtered
            .iter()
            .position(|&index| {
                picker.entries[index].account_pool_key().as_deref() == Some("openai-api")
            })
            .unwrap();
        picker.selected = selected;
        assert_eq!(
            picker.entries[picker.filtered[selected]].account_priority(),
            Some(0)
        );

        for (key, expected) in [(']', 1), ('[', 0), ('[', 0)] {
            app.handle_inline_interactive_key(KeyCode::Char(key), KeyModifiers::NONE)
                .unwrap();
            let saved = crate::auth::account_pool::AccountPool::load();
            assert_eq!(saved.priority("openai-api"), expected);
            assert_eq!(saved.members, pool.members);
            assert_eq!(saved.excluded, pool.excluded);
            let picker = app.inline_interactive_state.as_ref().unwrap();
            assert_eq!(picker.selected, selected);
            assert_eq!(
                picker.entries[picker.filtered[selected]].account_priority(),
                Some(expected)
            );
        }
        pool.set_priority("openai-api", u32::MAX);
        pool.save().unwrap();
        app.handle_inline_interactive_key(KeyCode::Char(']'), KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            crate::auth::account_pool::AccountPool::load().priority("openai-api"),
            u32::MAX
        );
        app.handle_inline_interactive_key(KeyCode::Char('r'), KeyModifiers::CONTROL)
            .unwrap();
        let saved = crate::auth::account_pool::AccountPool::load();
        assert!(!saved.priorities.contains_key("openai-api"));
        assert_eq!(
            saved.priority("openai-api"),
            crate::auth::account_pool::AccountPool::default().priority("openai-api")
        );
        assert_eq!(saved.members, pool.members);
        assert_eq!(saved.excluded, pool.excluded);

        app.open_account_picker(None);
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let entry = picker
            .entries
            .iter()
            .find(|entry| entry.account_pool_key().as_deref() == Some("openai-api"))
            .unwrap();
        assert_eq!(entry.account_priority(), Some(saved.priority("openai-api")));

        // Address the filtered credential, not the unfiltered row index.
        let picker = app.inline_interactive_state.as_mut().unwrap();
        let index = picker
            .entries
            .iter()
            .position(|entry| entry.account_pool_key().as_deref() == Some("openai-api"))
            .unwrap();
        picker.filtered = vec![index];
        picker.selected = 0;
        picker.filter = "OpenAI".into();
        app.handle_inline_interactive_key(KeyCode::Char(']'), KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            app.inline_interactive_state.as_ref().unwrap().filter,
            "OpenAI"
        );
        assert_eq!(
            crate::auth::account_pool::AccountPool::load().priority("openai-api"),
            saved.priority("openai-api") + 1
        );

        app.open_account_picker(None);
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|&index| picker.entries[index].account_pool_key().is_none())
            .unwrap();
        let before = crate::auth::account_pool::AccountPool::load();
        app.handle_inline_interactive_key(KeyCode::Char(']'), KeyModifiers::NONE)
            .unwrap();
        assert_eq!(crate::auth::account_pool::AccountPool::load(), before);
    });
}

#[test]
fn test_account_picker_supports_arrow_and_vim_navigation() {
    with_temp_jcode_home(|| {
        let now_ms = chrono::Utc::now().timestamp_millis();

        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "first".to_string(),
            access_token: "acc1".to_string(),
            refresh_token: "ref1".to_string(),
            id_token: None,
            account_id: Some("acct_1".to_string()),
            expires_at: Some(now_ms + 60_000),
            email: Some("first@example.com".to_string()),
        })
        .unwrap();
        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "second".to_string(),
            access_token: "acc2".to_string(),
            refresh_token: "ref2".to_string(),
            id_token: None,
            account_id: Some("acct_2".to_string()),
            expires_at: Some(now_ms + 60_000),
            email: Some("second@example.com".to_string()),
        })
        .unwrap();

        let mut app = create_test_app();
        app.input = "/account openai".to_string();
        app.submit_input();

        let initial_selected = app
            .inline_interactive_state
            .as_ref()
            .expect("inline account picker should open")
            .selected;
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert!(
            picker
                .entries
                .iter()
                .any(|entry| entry.name == "OpenAI Otter · f***t@example.com · unknown plan")
        );
        assert!(
            picker
                .entries
                .iter()
                .any(|entry| entry.name == "OpenAI Fox · s***d@example.com · unknown plan")
        );

        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
        let after_arrow = app.inline_interactive_state.as_ref().unwrap().selected;
        assert_eq!(after_arrow, initial_selected + 1);

        app.handle_key(KeyCode::Char('j'), KeyModifiers::CONTROL)
            .unwrap();
        let after_vim = app.inline_interactive_state.as_ref().unwrap().selected;
        assert_eq!(after_vim, after_arrow + 1);

        app.handle_key(KeyCode::Char('k'), KeyModifiers::CONTROL)
            .unwrap();
        assert_eq!(
            app.inline_interactive_state.as_ref().unwrap().selected,
            after_arrow
        );
    });
}
