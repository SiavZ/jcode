// Purpose: Check masked names, plan classification, switch targets and repeated usage decoration.
// Invariants: Keep exact action labels and route expired accounts to reauthentication.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/display_tests.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
use super::*;

#[test]
fn usage_decoration_is_idempotent_and_keeps_identity_and_commands() {
    use crate::tui::account_picker::{
        AccountPickerCommand, AccountPickerItem, AccountProviderKind,
    };
    let mut items = vec![AccountPickerItem::action(
        "openai",
        "OpenAI",
        "Use work",
        "old usage | me@example.com - valid",
        AccountPickerCommand::Switch {
            provider: AccountProviderKind::OpenAi,
            label: "test-usage-decoration-isolated".into(),
        },
    )];
    decorate_account_usage_items(&mut items);
    let first = (items[0].subtitle.clone(), items[0].details.clone());
    decorate_account_usage_items(&mut items);
    assert_eq!(first, (items[0].subtitle.clone(), items[0].details.clone()));
    assert!(items[0].subtitle.ends_with(" | me@example.com - valid"));
    assert!(
        matches!(&items[0].command, AccountPickerCommand::Switch { label, .. } if label == "test-usage-decoration-isolated")
    );
}

#[test]
fn saved_login_choices_preserve_all_named_account_switch_targets() {
    for provider in ["claude", "openai"] {
        for label in ["work", "personal", "custom-named-account"] {
            let entry = saved_login_entry(
                provider,
                provider,
                label,
                Some("me@example.com"),
                "work",
                false,
                true,
            );
            assert!(!entry.name.contains(label));
            assert!(entry.name.contains("m*@example.com"));
            assert!(entry.is_current);
            assert_eq!(entry.options[0].api_method, "sign in again");
            assert!(entry.options[0].detail.contains("Sign in again"));
            assert!(matches!(entry.action,
                    crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace { provider_id, label: target })
                    if provider_id == provider && target == label));
        }
    }
}

#[test]
fn saved_login_lists_distinguish_active_and_inactive_accounts_for_both_providers() {
    for provider in ["claude", "openai"] {
        let entries = [
            saved_login_entry(
                provider,
                provider,
                "personal",
                Some("personal@example.com"),
                "personal",
                false,
                true,
            ),
            saved_login_entry(
                provider,
                provider,
                "work",
                Some("work@example.com"),
                "work",
                false,
                false,
            ),
        ];
        assert_eq!(entries.iter().filter(|entry| entry.is_current).count(), 1);
        assert!(entries[0].options[0].detail.contains("active saved login"));
        assert!(entries[1].name.contains("w***k@example.com"));
        assert!(matches!(&entries[1].action,
                crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace { provider_id, label })
                if provider_id == provider && label == "work"));
    }
}

#[test]
fn expired_saved_login_starts_reauthentication_for_the_same_account() {
    let entry = saved_login_entry("claude", "Claude", "work", None, "work", true, false);
    assert!(entry.options[0].available);
    assert!(entry.options[0].detail.contains("expired"));
    assert!(!entry.is_current);
    assert!(entry.name.contains("Email unavailable"));
    assert!(matches!(entry.action,
            crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace { provider_id, label })
            if provider_id == "claude" && label == "work"));
}

#[test]
fn picker_names_show_masked_email() {
    assert_eq!(
        account_picker_display_name("Claude", "claude-otter", 1, Some("personal@example.com")),
        "Claude · p***l@example.com"
    );
    for email in [None, Some(""), Some("  ")] {
        assert_eq!(
            account_picker_display_name("Claude", "claude-otter", 1, email),
            "Claude · Email unavailable"
        );
    }
}

#[test]
fn animals_only_distinguish_duplicate_provider_logins() {
    assert_eq!(account_display_name("Claude", "claude-otter", 1), "Claude");
    assert_eq!(
        account_display_name("Claude", "claude-otter", 2),
        "Claude Otter"
    );
    assert_eq!(
        account_display_name("Claude", "claude-fox", 2),
        "Claude Fox"
    );
}

#[test]
fn custom_labels_remain_visible_even_for_a_single_account() {
    assert_eq!(account_display_name("Claude", "work", 1), "Claude · work");
    assert_eq!(
        account_display_name("OpenAI", "my-team-login", 1),
        "OpenAI · my-team-login"
    );
    assert_eq!(
        account_display_name("Claude", "claude-work", 1),
        "Claude · claude-work"
    );
}

#[test]
fn known_anthropic_plans_identify_personal_and_work_accounts() {
    assert_eq!(anthropic_account_use(Some("max")), "personal");
    assert_eq!(anthropic_account_use(Some("team")), "work");
    assert_eq!(anthropic_account_use(None), "unknown");
}
