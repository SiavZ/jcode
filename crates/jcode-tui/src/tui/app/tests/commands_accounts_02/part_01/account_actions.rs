// Purpose: Exercise account shorthand, label cancellation, inline login and saved provider settings.
// Invariants: Resolve actual stored labels and apply each explicit switch on one submission.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_account_switch_shorthand_switches_openai_account_by_label() {
    with_temp_jcode_home(|| {
        let now_ms = chrono::Utc::now().timestamp_millis();

        // `account_store::upsert_account` ignores the requested label for a new
        // account and assigns its own canonical one (`openai-<animal>`), so the
        // switch has to use the label it actually returns.
        let open_account = |account_id: &str, email: &str| crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: String::new(),
            access_token: "acc".to_string(),
            refresh_token: "ref".to_string(),
            id_token: None,
            account_id: Some(account_id.to_string()),
            expires_at: Some(now_ms + 60_000),
            email: Some(email.to_string()),
        };

        // Two accounts, because a single account is auto-activated on insert:
        // switching to the account that is already active would pass even if the
        // `/accounts switch` command did nothing. The first insert stays active
        // and the switch below has to move it to the second.
        let first =
            crate::auth::codex::upsert_account(open_account("acct_first", "first@example.com"))
                .unwrap();
        let second =
            crate::auth::codex::upsert_account(open_account("acct_second", "second@example.com"))
                .unwrap();
        assert_ne!(first, second, "the two inserts must get distinct labels");
        assert_eq!(
            crate::auth::codex::active_account_label().as_deref(),
            Some(first.as_str()),
            "the first inserted account is the active one before the switch"
        );

        // Window account pins are independent of the stored default and model route.
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            app.input = format!("/accounts switch {second}");
            app.submit_input();

            // Per-window accounts: the switch pins THIS window only. The
            // stored default (used by new windows) stays on the first account.
            assert_eq!(
                crate::auth::codex::active_account_label().as_deref(),
                Some(first.as_str()),
                "/accounts switch must not change the default for other windows"
            );
            let window = app.window_account("openai").expect("window account");
            assert_eq!(window.label.as_deref(), Some(second.as_str()));
            assert!(window.pinned);
            assert_eq!(
                app.session
                    .account_pins
                    .get("openai")
                    .map(|pin| pin.label.as_str()),
                Some(second.as_str()),
                "the pin is persisted on the session"
            );
            let last = &app.display_messages().last().unwrap().content;
            assert!(
                last.contains(&format!("This window now uses {second}"))
                    && last.contains(&format!("still {first}")),
                "{last}"
            );

            app.input = format!("/accounts default {second}");
            app.submit_input();
            assert_eq!(
                crate::auth::codex::active_account_label().as_deref(),
                Some(second.as_str()),
                "/accounts default changes the stored default"
            );
        });
    });
}

#[test]
fn test_account_picker_prompt_new_openai_label_cancel_clears_prompt() {
    let mut app = create_test_app();
    app.prompt_new_account_label(crate::tui::account_picker::AccountProviderKind::OpenAi);

    assert!(matches!(
        app.pending_account_input,
        Some(super::super::auth::PendingAccountInput::NewAccountLabel { ref provider_id, .. }) if provider_id == "openai"
    ));

    app.input = "/cancel".to_string();
    app.submit_input();

    assert!(app.pending_account_input.is_none());
    assert!(app.pending_login.is_none());
}

#[test]
fn test_login_command_opens_inline_login_picker() {
    let mut app = create_test_app();
    app.input = "/login".to_string();
    app.submit_input();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("/login should open inline login picker");
    assert_eq!(picker.kind, crate::tui::PickerKind::Login);
    assert!(app.pending_login.is_none());
}

#[test]
fn test_accounts_openai_compatible_settings_renders_provider_settings() {
    let mut app = create_test_app();
    app.input = "/accounts openai-compatible settings".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing settings output");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("OpenAI-compatible"));
    assert!(msg.content.contains("API base"));
    assert!(msg.content.contains("default-model"));
}

#[test]
fn test_accounts_default_provider_command_saves_config() {
    let _guard = crate::storage::lock_test_env();
    let mut app = create_test_app();
    app.input = "/accounts default-provider openai".to_string();
    app.submit_input();

    let cfg = crate::config::Config::load();
    assert_eq!(cfg.provider.default_provider.as_deref(), Some("openai"));
}

#[test]
fn test_commands_alias_shows_help() {
    let mut app = create_test_app();
    app.input = "/commands".to_string();
    app.submit_input();

    assert!(
        app.help_scroll.is_some(),
        "/commands should open help overlay"
    );
}

#[test]
fn test_account_switch_short_form_runs_on_one_enter() {
    with_temp_jcode_home(|| {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let claude_account = |email: &str| crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: String::new(),
            access: "acc".to_string(),
            refresh: "ref".to_string(),
            expires: now_ms + 60_000,
            email: Some(email.to_string()),
            subscription_type: Some("max".to_string()),
            scopes: Vec::new(),
        };
        let first = crate::auth::claude::upsert_account(claude_account("a@example.com")).unwrap();
        let second = crate::auth::claude::upsert_account(claude_account("b@example.com")).unwrap();
        assert_ne!(first, second);

        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();

        // The suggestion list offers `/accounts claude switch <label>`, a
        // different spelling of the same command. One Enter must run it.
        app.set_input_for_test(format!("/accounts switch {second}"));
        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        assert!(app.input.is_empty(), "command ran, input: {:?}", app.input);
        let window = app.window_account("claude").expect("window account");
        assert_eq!(window.label.as_deref(), Some(second.as_str()));
        assert!(window.pinned);

        // A partial command still completes on Enter instead of running.
        app.set_input_for_test("/acc");
        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        assert!(app.input.starts_with("/accounts"), "{:?}", app.input);
        assert_ne!(app.input, "/acc");
    });
}
