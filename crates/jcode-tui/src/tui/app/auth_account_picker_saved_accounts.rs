// Purpose: Represent existing OAuth accounts, add-login actions, usage details and masked account identities.
// Invariants: Prefer session selection over global defaults. Rendering an add action must not allocate a label.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/display_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_usage.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_inline_claude.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/display_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
use super::*;

#[path = "auth_account_usage.rs"]
mod account_usage;
use account_usage::account_usage_presentation;

pub(super) use account_usage::{poll_account_usage_refresh, start_account_usage_refresh};

/// Update metadata only; the picker keeps its filter, selected row and scroll.
pub(super) fn decorate_account_usage_items(
    items: &mut [crate::tui::account_picker::AccountPickerItem],
) {
    use crate::tui::account_picker::{AccountPickerCommand, AccountProviderKind};
    for item in items {
        let AccountPickerCommand::Switch { provider, label } = &item.command else {
            continue;
        };
        let provider = match provider {
            AccountProviderKind::Anthropic => "claude",
            AccountProviderKind::OpenAi => "openai",
        };
        let (capacity, details) = account_usage_presentation(provider, label);
        let identity = item
            .subtitle
            .split_once(" | ")
            .map(|(_, tail)| tail)
            .unwrap_or(&item.subtitle);
        item.subtitle = format!("{capacity} | {identity}");
        item.details = details;
    }
}

/// Saved credentials are switch actions, not new OAuth logins. Keep the exact
/// label in both the visible name and action, including single-account setups.
pub(super) fn saved_login_picker_entries(
    current_provider: &str,
    selected_label: Option<&str>,
) -> Vec<crate::tui::PickerEntry> {
    let mut entries = Vec::new();
    let now = chrono::Utc::now().timestamp_millis();
    let active = selected_login_label(
        "claude",
        current_provider,
        selected_label,
        crate::auth::claude::active_account_label(),
    );
    let accounts = match crate::auth::claude::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not load saved Claude login choices: {error}"
            ));
            Vec::new()
        }
    };
    for account in accounts {
        entries.push(saved_login_entry(
            "claude",
            "Claude",
            &account.label,
            account.email.as_deref(),
            anthropic_account_use(account.subscription_type.as_deref()),
            account.expires <= now,
            active.as_deref() == Some(account.label.as_str()),
        ));
    }
    let active = selected_login_label(
        "openai",
        current_provider,
        selected_label,
        crate::auth::codex::active_account_label(),
    );
    let accounts = match crate::auth::codex::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not load saved OpenAI login choices: {error}"
            ));
            Vec::new()
        }
    };
    for account in accounts {
        entries.push(saved_login_entry(
            "openai",
            "OpenAI",
            &account.label,
            account.email.as_deref(),
            "saved",
            account.expires_at.is_some_and(|expires| expires <= now),
            active.as_deref() == Some(account.label.as_str()),
        ));
    }
    entries.extend(new_login_account_entries());
    entries
}

/// Allocate no labels while rendering. The existing account-add action allocates
/// an unused label at selection time and aborts on allocation errors.
fn new_login_account_entries() -> Vec<crate::tui::PickerEntry> {
    use crate::tui::{AccountPickerAction, PickerAction, PickerEntry, PickerOption};
    [("claude", "Claude"), ("openai", "OpenAI")]
        .into_iter()
        .map(|(provider_id, provider_name)| PickerEntry {
            name: format!("{provider_name} · Add another account"),
            options: vec![PickerOption {
                provider: provider_id.to_string(),
                api_method: "new account".to_string(),
                available: true,
                detail: "Sign in with a new account without replacing saved credentials"
                    .to_string(),
                estimated_reference_cost_micros: None,
            }],
            action: PickerAction::Account(AccountPickerAction::Add {
                provider_id: provider_id.to_string(),
            }),
            selected_option: 0,
            is_current: false,
            is_default: false,
            is_favorite: false,
            recommended: false,
            recommendation_rank: usize::MAX,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: None,
        })
        .collect()
}

fn selected_login_label(
    provider: &str,
    current_provider: &str,
    bound: Option<&str>,
    saved: Option<String>,
) -> Option<String> {
    let matches = current_provider.eq_ignore_ascii_case(provider)
        || (provider == "claude" && current_provider.eq_ignore_ascii_case("anthropic"));
    if matches {
        bound.map(str::to_owned).or(saved)
    } else {
        saved
    }
}

#[cfg(test)]
mod saved_account_current_login_tests {
    use super::*;
    #[test]
    fn session_account_takes_precedence_over_global_saved_preference() {
        assert_eq!(
            selected_login_label("openai", "OpenAI", Some("work"), Some("personal".into()))
                .as_deref(),
            Some("work")
        );
        assert_eq!(
            selected_login_label("claude", "Anthropic", Some("personal"), Some("work".into()))
                .as_deref(),
            Some("personal")
        );
        assert_eq!(
            selected_login_label("openai", "Claude", Some("work"), Some("personal".into()))
                .as_deref(),
            Some("personal")
        );
    }
}

fn saved_login_entry(
    provider_id: &str,
    provider_name: &str,
    label: &str,
    email: Option<&str>,
    account_use: &str,
    expired: bool,
    active: bool,
) -> crate::tui::PickerEntry {
    use crate::tui::{AccountPickerAction, PickerAction, PickerEntry, PickerOption};
    PickerEntry {
        name: format!(
            "{provider_name} · {}",
            crate::auth::account_store::masked_account_name(email)
        ),
        options: vec![PickerOption {
            provider: provider_id.to_string(),
            api_method: "sign in again".to_string(),
            available: true,
            detail: format!(
                "Sign in again · {account_use} · {}{}",
                if expired { "expired" } else { "valid" },
                if active { " · active saved login" } else { "" }
            ),
            estimated_reference_cost_micros: None,
        }],
        action: PickerAction::Account(AccountPickerAction::Replace {
            provider_id: provider_id.to_string(),
            label: label.to_string(),
        }),
        selected_option: 0,
        is_current: active,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: usize::MAX,
        usage_score: 0,
        old: false,
        created_date: None,
        effort: None,
    }
}
mod management;
mod tables;

/// A provider name is enough when there is only one login. Animal names are
/// useful only when multiple logins of that provider need distinguishing.
pub(super) fn account_display_name(provider: &str, label: &str, account_count: usize) -> String {
    let generated = ["claude", "openai"].iter().any(|prefix| {
        (1..=32).any(|index| {
            label == crate::auth::account_store::canonical_account_label(prefix, index)
        }) || label
            .strip_prefix(&format!("{prefix}-animal-"))
            .is_some_and(|suffix| suffix.parse::<usize>().is_ok_and(|index| index > 32))
    });
    if !generated {
        return format!("{provider} · {label}");
    }
    if account_count <= 1 {
        return provider.to_string();
    }
    let animal = label
        .rsplit_once('-')
        .map(|(_, animal)| animal)
        .unwrap_or(label);
    let mut chars = animal.chars();
    let animal = chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_else(|| "Account".to_string());
    format!("{provider} {animal}")
}

/// Keep local aliases distinct while masking saved login identities.
pub(super) fn account_picker_display_name(
    provider: &str,
    label: &str,
    account_count: usize,
    email: Option<&str>,
) -> String {
    format!(
        "{} · {}",
        account_display_name(provider, label, account_count),
        crate::auth::account_store::masked_account_name(email)
    )
}

/// Anthropic exposes the subscription kind but not an explicit work/personal
/// flag. Team and enterprise plans are organizational; individual plans are
/// personal. Unknown values stay unknown rather than being guessed from email.
pub(super) fn anthropic_account_use(subscription_type: Option<&str>) -> &'static str {
    match subscription_type.map(str::to_ascii_lowercase).as_deref() {
        Some("team" | "enterprise" | "business") => "work",
        Some("free" | "pro" | "max") => "personal",
        _ => "unknown",
    }
}

#[cfg(test)]
#[path = "auth_account_picker_saved_accounts/display_tests.rs"]
mod account_display_tests;
#[cfg(test)]
mod login_additions_use_safe_account_add_actions_for_both_oauth_providers_regression {
    use super::*;
    #[test]
    fn login_additions_use_safe_account_add_actions_for_both_oauth_providers() {
        let entries = new_login_account_entries();
        assert_eq!(entries.len(), 2);
        for (entry, provider) in entries.iter().zip(["claude", "openai"]) {
            assert!(entry.name.contains("Add another account"));
            assert_eq!(entry.options.len(), 1);
            assert!(entry.options[0].available);
            assert_eq!(entry.options[0].api_method, "new account");
            assert!(!entry.is_current);
            assert!(!entry.is_default);
            assert!(matches!(&entry.action,
                crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Add { provider_id })
                if provider_id == provider));
        }
    }
}

#[cfg(test)]
mod login_picker_includes_additions_independently_of_saved_account_state_regression {
    use super::*;
    #[test]
    fn login_picker_includes_additions_independently_of_saved_account_state() {
        let entries = saved_login_picker_entries("OpenAI", Some("existing-account"));
        for provider in ["claude", "openai"] {
            assert_eq!(entries.iter().filter(|entry| matches!(&entry.action,
                crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Add { provider_id })
                if provider_id == provider)).count(), 1);
        }
    }
}
