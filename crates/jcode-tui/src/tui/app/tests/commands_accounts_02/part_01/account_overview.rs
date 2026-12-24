// Purpose: Render current accounts, add and refresh actions and filtered account lists.
// Invariants: Mask identities, show the target and window scope, and keep empty search recovery visible.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

#[test]
fn test_account_ux_overview_focuses_current_claude_code_instance() {
    with_temp_jcode_home(|| {
        let home = crate::storage::jcode_dir().unwrap();
        std::fs::write(
            home.join("config.toml"),
            format!(
                "[provider.claude_code]\ndefault_instance = \"personal\"\n\
                 [[provider.claude_code.instances]]\nid = \"personal\"\nhome = {:?}\n\
                 [[provider.claude_code.instances]]\nid = \"work\"\nhome = {:?}\n",
                home.join("personal").display().to_string(),
                home.join("work").display().to_string(),
            ),
        )
        .unwrap();
        crate::config::invalidate_config_cache();
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("Claude Code".to_string());
        app.replace_window_accounts(vec![crate::protocol::SessionAccountInfo {
            provider: "claude-code".to_string(),
            label: Some("work".to_string()),
            pinned: true,
            is_default: false,
            home: None,
        }]);

        app.open_account_picker(None);
        let state = app.inline_interactive_state.as_ref().unwrap();
        assert!(matches!(
            &state.selected_entry().unwrap().action,
            crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
                provider_id, label,
            }) if provider_id == "claude-code" && label == "work"
        ));
        assert!(state.selected_entry().unwrap().is_current);
    });
}

#[test]
fn test_account_ux_overview_includes_implicit_current_claude_code_instance() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("claude-code".to_string());
        app.open_account_picker(None);
        let state = app.inline_interactive_state.as_ref().unwrap();
        assert!(matches!(
            &state.selected_entry().unwrap().action,
            crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
                provider_id, label,
            }) if provider_id == "claude-code" && label == "default"
        ));
    });
}

#[test]
fn test_account_ux_center_does_not_duplicate_provider_settings() {
    with_temp_jcode_home(|| {
        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "openai-otter".to_string(),
            access_token: "acc".into(),
            refresh_token: "ref".into(),
            id_token: None,
            account_id: None,
            expires_at: None,
            email: None,
        })
        .unwrap();
        let mut app = create_test_app();
        app.open_account_center(Some("openai"));
        let mut picker = app.account_picker_overlay.as_ref().unwrap().borrow_mut();
        for character in "Saved auth entry".chars() {
            picker
                .handle_overlay_key(KeyCode::Char(character), KeyModifiers::empty())
                .unwrap();
        }
        assert_eq!(picker.debug_memory_profile()["filtered_count"], 0);
        assert!(!matches!(
            picker
                .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                .unwrap(),
            crate::tui::account_picker::OverlayAction::Execute(_)
        ));
        picker
            .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
            .unwrap();
        for character in "Provider settings".chars() {
            picker
                .handle_overlay_key(KeyCode::Char(character), KeyModifiers::empty())
                .unwrap();
        }
        assert_eq!(picker.debug_memory_profile()["filtered_count"], 1);
        assert!(matches!(
            picker
                .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                .unwrap(),
            crate::tui::account_picker::OverlayAction::Continue
        ));
        assert_eq!(picker.debug_memory_profile()["view"], "provider_settings");
        for character in "Usage & provider settings".chars() {
            picker
                .handle_overlay_key(KeyCode::Char(character), KeyModifiers::empty())
                .unwrap();
        }
        assert_eq!(picker.debug_memory_profile()["filtered_count"], 1);
        assert!(matches!(
            picker
                .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                .unwrap(),
            crate::tui::account_picker::OverlayAction::Execute(
                crate::tui::account_picker::AccountPickerCommand::SubmitInput(command)
            ) if command == "/accounts openai settings"
        ));
    });
}

#[test]
fn test_account_ux_add_and_refresh_render_exact_target_and_masked_identity() {
    with_temp_jcode_home(|| {
        let _render_lock = crate::tui::ui::render_state_test_lock();
        let (claude_label, _) = store_two_claude_accounts();
        let openai_label = crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "openai-otter".to_string(),
            access_token: "synthetic-access".into(),
            refresh_token: "synthetic-refresh".into(),
            id_token: None,
            account_id: None,
            expires_at: None,
            email: Some("otter@example.invalid".to_string()),
        })
        .unwrap();
        let mut app = create_test_app();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(300, 50)).unwrap();

        for (provider, label, email, masked_email) in [
            (
                "claude",
                claude_label,
                "first@example.com",
                "f***t@example.com",
            ),
            (
                "openai",
                openai_label,
                "otter@example.invalid",
                "o***r@example.invalid",
            ),
        ] {
            for (filter, expected_detail, command) in [
                (
                    "Add new account".to_string(),
                    "Existing saved accounts are kept.".to_string(),
                    Some(format!("/accounts {provider} add")),
                ),
                (
                    format!("Re-login account `{label}`"),
                    masked_email.to_string(),
                    None,
                ),
            ] {
                if command.is_some() {
                    app.open_account_add_replace_flow(Some(provider));
                } else {
                    app.open_account_center(Some(provider));
                    let mut picker = app.account_picker_overlay.as_ref().unwrap().borrow_mut();
                    picker.select_account(provider, Some(&label));
                    assert!(matches!(
                        picker
                            .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                            .unwrap(),
                        crate::tui::account_picker::OverlayAction::Continue
                    ));
                }
                {
                    let mut picker = app.account_picker_overlay.as_ref().unwrap().borrow_mut();
                    for character in filter.chars() {
                        picker
                            .handle_overlay_key(KeyCode::Char(character), KeyModifiers::empty())
                            .unwrap();
                    }
                    assert_eq!(picker.debug_memory_profile()["filtered_count"], 1);
                }
                terminal
                    .draw(|frame| crate::tui::ui::draw(frame, &app))
                    .unwrap();
                let text = buffer_to_text(&terminal);
                assert!(text.contains(&filter), "action title missing:\n{text}");
                assert!(
                    text.contains(&expected_detail),
                    "action scope or exact masked identity missing:\n{text}"
                );
                assert!(!text.contains(email), "raw email exposed:\n{text}");
                // Inspect the emitted command without dispatching it or starting OAuth.
                let action = app
                    .account_picker_overlay
                    .as_ref()
                    .unwrap()
                    .borrow_mut()
                    .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
                    .unwrap();
                use crate::tui::account_picker::{
                    AccountPickerCommand, AccountProviderKind, OverlayAction,
                };
                match (command, action) {
                    (
                        Some(expected),
                        OverlayAction::Execute(AccountPickerCommand::SubmitInput(actual)),
                    ) => {
                        assert_eq!(actual, expected);
                    }
                    (
                        None,
                        OverlayAction::Execute(AccountPickerCommand::Login {
                            provider: actual_provider,
                            label: actual_label,
                        }),
                    ) => {
                        assert_eq!(actual_label, label);
                        assert!(matches!(
                            (provider, actual_provider),
                            ("claude", AccountProviderKind::Anthropic)
                                | ("openai", AccountProviderKind::OpenAi)
                        ));
                    }
                    _ => panic!("unexpected account action"),
                }
            }
        }
        assert_eq!(crate::auth::claude::list_accounts().unwrap().len(), 2);
        assert_eq!(crate::auth::codex::list_accounts().unwrap().len(), 1);
    });
}

#[test]
fn test_account_ux_saved_account_actions_explain_window_scope() {
    with_temp_jcode_home(|| {
        store_two_claude_accounts();
        let app = create_test_app();
        let provider = crate::provider_catalog::login_providers()
            .iter()
            .find(|provider| provider.id == "claude")
            .copied()
            .unwrap();
        let mut items = Vec::new();
        app.append_anthropic_account_picker_items(&mut items, provider);
        let switches: Vec<_> = items
            .iter()
            .filter(|item| {
                matches!(
                    item.command,
                    crate::tui::account_picker::AccountPickerCommand::Switch { .. }
                )
            })
            .collect();
        assert_eq!(switches.len(), 2);
        assert!(
            switches
                .iter()
                .all(|item| item.title.contains("this window"))
        );
    });
}

#[test]
fn test_account_ux_single_filtered_account_stays_visible_in_full_frame() {
    with_temp_jcode_home(|| {
        let _render_lock = crate::tui::ui::render_state_test_lock();
        store_two_claude_accounts();
        let mut app = create_test_app();
        app.open_account_picker(Some("claude"));
        for character in "Claude Otter".chars() {
            app.handle_key(KeyCode::Char(character), KeyModifiers::empty())
                .unwrap();
        }
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert_eq!(picker.filtered.len(), 1);
        // The picker shows the login email next to the name (upstream 3b52c5430).
        assert_eq!(
            picker.selected_entry().unwrap().name,
            "Claude Otter · f***t@example.com · unknown plan"
        );

        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
        let text = buffer_to_text(&terminal);
        assert!(text.contains("Ctrl+D"), "account hint missing:\n{text}");
        assert!(
            text.contains("▸ Claude Otter"),
            "selected account must stay visible alongside its hint:\n{text}"
        );
    });
}

#[test]
fn test_account_ux_empty_search_shows_no_matches_in_full_frame() {
    with_temp_jcode_home(|| {
        let _render_lock = crate::tui::ui::render_state_test_lock();
        store_two_claude_accounts();
        let mut app = create_test_app();
        app.open_account_picker(Some("claude"));
        for character in "zzzzzz".chars() {
            app.handle_key(KeyCode::Char(character), KeyModifiers::empty())
                .unwrap();
        }
        assert!(
            app.inline_interactive_state
                .as_ref()
                .unwrap()
                .filtered
                .is_empty()
        );
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
        let text = buffer_to_text(&terminal);
        assert!(
            text.contains("no matches"),
            "empty-state message missing:\n{text}"
        );
        assert!(
            text.contains("Esc clear filter"),
            "recovery hint missing:\n{text}"
        );
    });
}
