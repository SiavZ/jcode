// Purpose: Translate interactive actions and slash commands into local account operations and settings changes.
// Invariants: Resolve typed masked targets before dispatch and preserve window-specific switching semantics.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_command_unit_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_provider_settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// └── crates/jcode-tui/src/tui/app/window_account/remote.rs
#[path = "auth_provider_settings.rs"]
mod auth_provider_settings;
use super::*;
use auth_provider_settings::{
    parse_claude_code_cli, save_claude_code_cli_setting, save_copilot_premium_setting,
};
#[path = "auth_account_commands/parser.rs"]
mod parser;
#[path = "auth_account_commands/settings.rs"]
mod settings;
#[path = "auth_account_commands/ssh.rs"]
mod ssh;
#[path = "auth_account_commands/targets.rs"]
mod targets;
use parser::parse_account_command;

pub(crate) use parser::{requests_account_center, same_account_command};

pub(crate) use settings::save_openai_fast_setting_local;
use settings::{
    OpenAiCompatSetting, save_chatgpt_web_setting_local, save_default_model_setting,
    save_default_provider_setting, save_openai_compat_setting, save_openai_effort_setting_local,
    save_openai_transport_setting_local,
};
#[cfg(test)]
use ssh::ssh_account_runtime_args;

pub(crate) use ssh::{
    execute_account_command_remote, handle_account_command_remote, handle_ssh_usage_command_remote,
};

pub(crate) use targets::resolve_account_provider_descriptor;
use targets::resolve_masked_target;

pub(crate) fn handle_auth_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed == "/auth" {
        app.show_auth_status();
        return true;
    }

    if let Some(rest) = trimmed.strip_prefix("/auth doctor") {
        let provider_id = (!rest.trim().is_empty()).then(|| rest.trim().to_string());
        app.push_display_message(DisplayMessage::system(render_auth_doctor_markdown(
            provider_id.as_deref(),
        )));
        return true;
    }

    if trimmed == "/login" {
        app.show_interactive_login();
        return true;
    }

    if trimmed == "/logout" {
        app.show_interactive_logout();
        return true;
    }

    if let Some(provider) = trimmed
        .strip_prefix("/login ")
        .or_else(|| trimmed.strip_prefix("/auth "))
    {
        if crate::provider_catalog::is_auto_api_key_login_alias(provider) {
            app.start_auto_api_key_login();
            return true;
        }
        let providers = crate::provider_catalog::tui_login_providers();
        if let Some(provider) =
            crate::provider_catalog::resolve_login_selection(provider, &providers)
        {
            app.start_login_provider(provider);
        } else {
            let valid = providers
                .iter()
                .map(|provider| provider.id)
                .collect::<Vec<_>>()
                .join(", ");
            app.push_display_message(DisplayMessage::error(format!(
                "Unknown provider '{}'. Use: {}",
                provider.trim(),
                valid
            )));
        }
        return true;
    }

    if let Some(provider) = trimmed.strip_prefix("/logout ") {
        if matches!(provider.trim(), "all" | "*") {
            app.start_logout_all();
            return true;
        }
        let providers = crate::provider_catalog::tui_login_providers();
        if let Some(provider) =
            crate::provider_catalog::resolve_login_selection(provider, &providers)
        {
            app.start_logout_provider(provider);
        } else {
            let valid = providers
                .iter()
                .map(|provider| provider.id)
                .collect::<Vec<_>>()
                .join(", ");
            app.push_display_message(DisplayMessage::error(format!(
                "Unknown provider '{}'. Use: {}",
                provider.trim(),
                valid
            )));
        }
        return true;
    }

    if matches!(
        trimmed,
        "/hosted status" | "/subscription" | "/subscription status"
    ) {
        app.show_jcode_subscription_status();
        return true;
    }

    if trimmed == "/hosted" || trimmed == "/subscribe" {
        app.show_subscribe_pitch();
        return true;
    }

    if let Some(parsed) = parse_account_command(trimmed) {
        match parsed.and_then(|cmd| {
            resolve_masked_target(cmd, app.is_remote || crate::tui::is_ssh_remote())
        }) {
            Ok(AccountCommand::OpenOverlay { provider_filter })
                if trimmed.starts_with("/account") && !trimmed.starts_with("/accounts") =>
            {
                app.open_account_picker(provider_filter.as_deref())
            }
            Ok(command) => execute_account_command_local(app, command),
            Err(message) => app.push_display_message(DisplayMessage::error(message)),
        }
        return true;
    }

    false
}

/// Inline `/accounts` picker rows that change which account a window uses.
pub(crate) fn account_command_from_inline_action(
    action: &crate::tui::AccountPickerAction,
) -> Option<AccountCommand> {
    match action {
        crate::tui::AccountPickerAction::Switch { provider_id, label } => {
            Some(AccountCommand::UseInWindow {
                provider_id: provider_id.clone(),
                label: label.clone(),
            })
        }
        crate::tui::AccountPickerAction::SetDefault { provider_id, label } => {
            Some(AccountCommand::SetDefault {
                provider_id: provider_id.clone(),
                label: label.clone(),
            })
        }
        _ => None,
    }
}

/// Translate typed account-picker commands directly into [`AccountCommand`]s.
///
/// This is the typed bridge for picker actions: it avoids rendering the
/// action into a `/accounts ...` string and re-parsing it through the slash
/// command grammar (which broke for labels containing spaces and coupled
/// picker behavior to the CLI grammar). `SubmitInput` items still carry
/// free-form command strings and are not handled here.
pub(crate) fn account_command_from_picker(
    command: &crate::tui::account_picker::AccountPickerCommand,
) -> Option<AccountCommand> {
    use crate::tui::account_picker::{AccountPickerCommand, AccountProviderKind};

    fn provider_id(provider: &AccountProviderKind) -> String {
        match provider {
            AccountProviderKind::Anthropic => "claude".to_string(),
            AccountProviderKind::OpenAi => "openai".to_string(),
        }
    }

    match command {
        AccountPickerCommand::Switch { provider, label } => Some(AccountCommand::UseInWindow {
            provider_id: provider_id(provider),
            label: label.clone(),
        }),
        AccountPickerCommand::SetDefault { provider, label } => Some(AccountCommand::SetDefault {
            provider_id: provider_id(provider),
            label: label.clone(),
        }),
        AccountPickerCommand::Unpin { provider } => Some(AccountCommand::Unpin {
            provider_id: Some(provider_id(provider)),
        }),
        AccountPickerCommand::ToggleFailover => None,
        AccountPickerCommand::Login { provider, label } => Some(AccountCommand::Reauthenticate {
            provider_id: provider_id(provider),
            label: label.clone(),
        }),
        AccountPickerCommand::Replace { provider, label } => Some(AccountCommand::Replace {
            provider_id: provider_id(provider),
            label: label.clone(),
        }),
        AccountPickerCommand::Rename { provider, label } => Some(AccountCommand::Rename {
            provider_id: provider_id(provider),
            label: label.clone(),
            new_label: None,
        }),
        AccountPickerCommand::Remove { provider, label } => Some(AccountCommand::Remove {
            provider_id: provider_id(provider),
            label: label.clone(),
        }),
        AccountPickerCommand::ClaudeCodeCli { label, enabled, .. } => {
            Some(AccountCommand::SetClaudeCodeCli {
                label: label.clone(),
                enabled: *enabled,
            })
        }
        AccountPickerCommand::SubmitInput(_)
        | AccountPickerCommand::OpenProviderSettings
        | AccountPickerCommand::OpenAccountCenter { .. }
        | AccountPickerCommand::OpenAddReplaceFlow { .. }
        | AccountPickerCommand::PromptValue { .. }
        | AccountPickerCommand::PromptNew { .. } => None,
    }
}

pub(crate) fn execute_account_command_local(app: &mut App, command: AccountCommand) {
    if crate::tui::is_ssh_remote() {
        match command {
            AccountCommand::OpenOverlay { provider_filter } => {
                app.open_remote_account_picker(provider_filter.as_deref())
            }
            _ => app.remote_account_management_notice(),
        }
        return;
    }
    match command {
        AccountCommand::ChooseAddProvider => app.open_account_add_replace_flow(None),
        AccountCommand::OpenOverlay { provider_filter } => {
            app.open_account_center(provider_filter.as_deref())
        }
        AccountCommand::Doctor { provider_id } => app.push_display_message(DisplayMessage::system(
            render_auth_doctor_markdown(provider_id.as_deref()),
        )),
        AccountCommand::ShowSettings { provider_id } => app.push_display_message(
            DisplayMessage::system(render_provider_settings_markdown(app, &provider_id)),
        ),
        AccountCommand::Login { provider_id } => {
            match resolve_account_provider_descriptor(&provider_id) {
                Some(provider) => app.start_login_provider(provider),
                None => app.push_display_message(DisplayMessage::error(format!(
                    "Unknown provider {}.",
                    provider_id
                ))),
            }
        }
        AccountCommand::JcodeStatus => app.show_jcode_subscription_status(),
        AccountCommand::JcodeManage => app.open_jcode_account_management(),
        AccountCommand::JcodeLogout => app.start_jcode_account_logout(),
        AccountCommand::Add { provider_id, label } => {
            execute_account_add_local(app, &provider_id, label.as_deref())
        }
        AccountCommand::Reauthenticate { provider_id, label } => {
            app.reauthenticate_saved_account(&provider_id, &label);
        }
        AccountCommand::Replace { provider_id, label } => {
            app.replace_saved_account(&provider_id, &label);
        }
        AccountCommand::Rename {
            provider_id,
            label,
            new_label,
        } => {
            if let Some(new_label) = new_label {
                app.rename_saved_account(&provider_id, &label, &new_label);
            } else {
                app.push_display_message(DisplayMessage::system(format!(
                    "Enter a new name for {provider_id} account `{label}`, then press Enter. Use /cancel to abort."
                )));
                app.pending_account_input =
                    Some(PendingAccountInput::Rename { provider_id, label });
                app.set_status_notice("Accounts: enter a new account name");
            }
        }
        command @ (AccountCommand::UseInWindow { .. }
        | AccountCommand::SetDefault { .. }
        | AccountCommand::Unpin { .. }
        | AccountCommand::Failover(_)) => app.execute_window_account_command_local(command),
        AccountCommand::Remove { provider_id, label } => match provider_id.as_str() {
            "claude" => app.remove_account(&label),
            "openai" => app.remove_openai_account(&label),
            _ => app.push_display_message(DisplayMessage::error(format!(
                "Provider {} does not support account removal.",
                provider_id
            ))),
        },
        AccountCommand::SetDefaultProvider(provider) => {
            save_default_provider_setting(app, provider.as_deref())
        }
        AccountCommand::SetDefaultModel(model) => save_default_model_setting(app, model.as_deref()),
        AccountCommand::SetOpenAiTransport(value) => {
            save_openai_transport_setting_local(app, value.as_deref())
        }
        AccountCommand::SetOpenAiEffort(value) => {
            save_openai_effort_setting_local(app, value.as_deref())
        }
        AccountCommand::SetOpenAiFast(enabled) => save_openai_fast_setting_local(app, enabled),
        AccountCommand::SetChatGptWeb(enabled) => save_chatgpt_web_setting_local(app, enabled),
        AccountCommand::SetClaudeCodeCli { label, enabled } => {
            save_claude_code_cli_setting(app, &label, enabled)
        }
        AccountCommand::SetCopilotPremium(mode) => {
            save_copilot_premium_setting(app, mode.as_deref())
        }
        AccountCommand::SetOpenAiCompatApiBase(value) => {
            save_openai_compat_setting(app, OpenAiCompatSetting::ApiBase, value.as_deref())
        }
        AccountCommand::SetOpenAiCompatApiKeyName(value) => {
            save_openai_compat_setting(app, OpenAiCompatSetting::ApiKeyName, value.as_deref())
        }
        AccountCommand::SetOpenAiCompatEnvFile(value) => {
            save_openai_compat_setting(app, OpenAiCompatSetting::EnvFile, value.as_deref())
        }
        AccountCommand::SetOpenAiCompatDefaultModel(value) => {
            save_openai_compat_setting(app, OpenAiCompatSetting::DefaultModel, value.as_deref())
        }
    }
}

fn execute_account_add_local(app: &mut App, provider_id: &str, label: Option<&str>) {
    match provider_id {
        "claude" => {
            let target = match label.map(str::trim).filter(|label| !label.is_empty()) {
                Some(existing) => existing.to_string(),
                None => match crate::auth::claude::next_account_label() {
                    Ok(label) => label,
                    Err(e) => {
                        app.push_display_message(DisplayMessage::error(format!(
                            "Failed to prepare Claude account: {}",
                            e
                        )));
                        return;
                    }
                },
            };
            app.start_claude_login_for_account(&target)
        }
        "openai" => {
            let target = match label.map(str::trim).filter(|label| !label.is_empty()) {
                Some(existing) => existing.to_string(),
                None => match crate::auth::codex::next_account_label() {
                    Ok(label) => label,
                    Err(e) => {
                        app.push_display_message(DisplayMessage::error(format!(
                            "Failed to prepare OpenAI account: {}",
                            e
                        )));
                        return;
                    }
                },
            };
            app.start_openai_login_for_account(&target)
        }
        other => match resolve_account_provider_descriptor(other) {
            Some(provider) => app.start_login_provider(provider),
            None => app.push_display_message(DisplayMessage::error(format!(
                "Unknown provider {}.",
                other
            ))),
        },
    }
}

#[path = "auth_account_commands/diagnostics.rs"]
mod diagnostics;
use diagnostics::render_auth_doctor_markdown;
use diagnostics::render_provider_settings_markdown;
#[cfg(test)]
#[path = "auth_account_command_unit_tests.rs"]
mod tests;
