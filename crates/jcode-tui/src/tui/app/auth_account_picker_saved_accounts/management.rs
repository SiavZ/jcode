// Purpose: Append Claude and OpenAI account management rows with expiration and usage details.
// Invariants: Attach switch and removal actions to the original label and keep extended details out of compact subtitles.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_usage.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn append_anthropic_account_picker_items(
        &self,
        items: &mut Vec<crate::tui::account_picker::AccountPickerItem>,
        provider: crate::provider_catalog::LoginProviderDescriptor,
    ) {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let accounts = crate::auth::claude::list_accounts().unwrap_or_default();
        let claude_code = crate::auth::claude_code::settings();
        for account in &accounts {
            let status = if account.expires > now_ms {
                "valid"
            } else {
                "expired"
            };
            let email = crate::auth::account_store::masked_account_name(account.email.as_deref());
            let plan = account.subscription_type.as_deref().unwrap_or("unknown");
            let account_use = anthropic_account_use(account.subscription_type.as_deref());
            let label = account.label.clone();
            let display_name = account_display_name("Claude", &label, accounts.len());
            let scope_suffix = self.account_row_scope_suffix("claude", &label);
            let (capacity, details) = account_usage_presentation("claude", &label);
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Use {display_name} in this window"),
                format!("{capacity} | {email} - {account_use} - {status} - plan {plan}{scope_suffix}"),
                crate::tui::account_picker::AccountPickerCommand::Switch {
                    provider: crate::tui::account_picker::AccountProviderKind::Anthropic,
                    label: label.clone(),
                },
            ).with_details(details));
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Re-login account `{label}`"),
                format!("Refresh OAuth tokens for `{label}`"),
                crate::tui::account_picker::AccountPickerCommand::Login {
                    provider: crate::tui::account_picker::AccountProviderKind::Anthropic,
                    label: label.clone(),
                },
            ));
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Rename account `{label}`"),
                "Change this saved login's label",
                crate::tui::account_picker::AccountPickerCommand::Rename {
                    provider: crate::tui::account_picker::AccountProviderKind::Anthropic,
                    label: label.clone(),
                },
            ));
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Remove account `{label}`"),
                format!("Delete saved credentials for `{label}`"),
                crate::tui::account_picker::AccountPickerCommand::Remove {
                    provider: crate::tui::account_picker::AccountProviderKind::Anthropic,
                    label: label.clone(),
                },
            ));
            let via_cli = claude_code.routes_jcode_account(&label);
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!(
                    "Transport: {}",
                    if via_cli {
                        "Claude Code CLI"
                    } else {
                        "native API"
                    }
                ),
                if via_cli {
                    "Enter: back to jcode's native API only"
                } else {
                    "Enter: also run this account through the official `claude` CLI"
                },
                crate::tui::account_picker::AccountPickerCommand::ClaudeCodeCli {
                    provider: crate::tui::account_picker::AccountProviderKind::Anthropic,
                    label: label.clone(),
                    enabled: !via_cli,
                },
            ));
        }
    }

    pub(in crate::tui::app) fn append_openai_account_picker_items(
        &self,
        items: &mut Vec<crate::tui::account_picker::AccountPickerItem>,
        provider: crate::provider_catalog::LoginProviderDescriptor,
    ) {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let accounts = crate::auth::codex::list_accounts().unwrap_or_default();
        for account in &accounts {
            let status = match account.expires_at {
                Some(expires_at) if expires_at > now_ms => "valid",
                Some(_) => "expired",
                None => "valid",
            };
            let email = crate::auth::account_store::masked_account_name(account.email.as_deref());
            let label = account.label.clone();
            let display_name = account_display_name("OpenAI", &label, accounts.len());
            let account_id = account.account_id.as_deref().unwrap_or("unknown");
            let scope_suffix = self.account_row_scope_suffix("openai", &label);
            let (capacity, mut details) = account_usage_presentation("openai", &label);
            details.extend(openai_account_usage_details(&label));
            items.push(
                crate::tui::account_picker::AccountPickerItem::action(
                    provider.id,
                    provider.display_name,
                    format!("Use {display_name} in this window"),
                    format!("{capacity} | {email} - {status} - acct {account_id}{scope_suffix}"),
                    crate::tui::account_picker::AccountPickerCommand::Switch {
                        provider: crate::tui::account_picker::AccountProviderKind::OpenAi,
                        label: label.clone(),
                    },
                )
                .with_details(details),
            );
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Re-login account `{label}`"),
                format!("Refresh OpenAI OAuth tokens for `{label}`"),
                crate::tui::account_picker::AccountPickerCommand::Login {
                    provider: crate::tui::account_picker::AccountProviderKind::OpenAi,
                    label: label.clone(),
                },
            ));
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Rename account `{label}`"),
                "Change this saved login's label",
                crate::tui::account_picker::AccountPickerCommand::Rename {
                    provider: crate::tui::account_picker::AccountProviderKind::OpenAi,
                    label: label.clone(),
                },
            ));
            items.push(crate::tui::account_picker::AccountPickerItem::action(
                provider.id,
                provider.display_name,
                format!("Remove account `{label}`"),
                format!("Delete saved credentials for `{label}`"),
                crate::tui::account_picker::AccountPickerCommand::Remove {
                    provider: crate::tui::account_picker::AccountProviderKind::OpenAi,
                    label: label.clone(),
                },
            ));
        }
    }
}

/// Keep full usage out of compact list subtitles, which are intentionally truncated.
fn openai_account_usage_details(label: &str) -> Vec<(String, String)> {
    let mut details = vec![(
        "Full usage details".to_string(),
        "/accounts openai settings".to_string(),
    )];
    details.extend(crate::provider_activity::openai_oauth_usage_summary(label));
    details
}
