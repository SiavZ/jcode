// Purpose: Route account and usage commands through the attached daemon or SSH runtime.
// Invariants: Preserve labeled arguments and explicit removal confirmation and keep host-only mutations on the remote side.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend/settings.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_command_unit_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
use super::*;

pub(crate) async fn handle_account_command_remote(
    app: &mut App,
    trimmed: &str,
    remote: &mut crate::tui::backend::RemoteConnection,
) -> anyhow::Result<bool> {
    if crate::tui::is_ssh_remote() {
        let words: Vec<_> = trimmed.split_whitespace().collect();
        if words.get(0..2) == Some(&["/auth", "doctor"][..]) {
            let args = std::iter::once("doctor".to_string())
                .chain(words[2..].iter().map(|word| word.to_string()))
                .collect();
            remote.runtime_command("ssh_account", args).await?;
            return Ok(true);
        }
    }
    let Some(parsed) = parse_account_command(trimmed) else {
        return Ok(false);
    };
    match parsed.and_then(|cmd| resolve_masked_target(cmd, true)) {
        Ok(AccountCommand::Remove { provider_id, label })
            if crate::tui::is_ssh_remote() && label.ends_with(" confirm") =>
        {
            let target = label.strip_suffix(" confirm").unwrap_or(&label);
            remote
                .runtime_command(
                    "ssh_account",
                    vec![
                        "remove".into(),
                        provider_id,
                        target.to_string(),
                        "confirm".into(),
                    ],
                )
                .await?;
        }
        Ok(command) => execute_account_command_remote(app, command, remote).await?,
        Err(message) => app.push_display_message(DisplayMessage::error(message)),
    }
    Ok(true)
}

/// SSH account commands execute on the runtime host without reading laptop
/// auth/config. Normal local shared-daemon clients keep their local behavior.
pub(crate) async fn execute_account_command_remote(
    app: &mut App,
    command: AccountCommand,
    remote: &mut crate::tui::backend::RemoteConnection,
) -> anyhow::Result<()> {
    // Ordinary shared-daemon clients run on the same host as their auth/config.
    // is_remote means wire-connected, not SSH. Only SSH/cloud must isolate the
    // laptop stores. Named switches remain daemon-only for every wire client.
    if !crate::tui::is_ssh_remote()
        && !matches!(
            &command,
            AccountCommand::UseInWindow { .. }
                | AccountCommand::SetDefault { .. }
                | AccountCommand::Unpin { .. }
                | AccountCommand::Failover(_)
        )
    {
        match command {
            AccountCommand::SetOpenAiTransport(value) => {
                save_openai_transport_setting_local(app, value.as_deref());
                remote
                    .set_transport(value.as_deref().unwrap_or("auto"))
                    .await?;
            }
            AccountCommand::SetOpenAiEffort(value) => {
                save_openai_effort_setting_local(app, value.as_deref());
                if let Some(value) = value.as_deref() {
                    remote.set_reasoning_effort(value).await?;
                }
            }
            AccountCommand::SetOpenAiFast(enabled) => {
                save_openai_fast_setting_local(app, enabled);
                remote
                    .set_service_tier(if enabled { "priority" } else { "off" })
                    .await?;
            }
            other => execute_account_command_local(app, other),
        }
        return Ok(());
    }
    if crate::tui::is_ssh_remote() {
        match &command {
            AccountCommand::Login { provider_id }
            | AccountCommand::Add {
                provider_id,
                label: None,
            } => {
                app.handle_ssh_login_command(&format!("/login {provider_id}"));
                return Ok(());
            }
            AccountCommand::Add {
                provider_id,
                label: Some(label),
            } => {
                app.start_ssh_account_login(provider_id, label);
                return Ok(());
            }
            _ => {}
        }
        if let Some(args) = ssh_account_runtime_args(&command) {
            remote.runtime_command("ssh_account", args).await?;
            return Ok(());
        }
    }
    match command {
        AccountCommand::OpenOverlay { provider_filter } => {
            app.open_account_center(provider_filter.as_deref());
        }
        AccountCommand::Doctor { provider_id } => {
            execute_account_command_local(app, AccountCommand::Doctor { provider_id })
        }
        command @ (AccountCommand::UseInWindow { .. }
        | AccountCommand::SetDefault { .. }
        | AccountCommand::Unpin { .. }
        | AccountCommand::Failover(_)) => {
            app.execute_window_account_command_remote(command, remote)
                .await?
        }
        _ => app.remote_account_management_notice(),
    }
    Ok(())
}

pub(super) fn ssh_account_runtime_args(command: &AccountCommand) -> Option<Vec<String>> {
    let args = match command {
        AccountCommand::Doctor { provider_id } => std::iter::once("doctor".to_string())
            .chain(provider_id.clone())
            .collect(),
        AccountCommand::ShowSettings { provider_id } => {
            vec!["settings".into(), provider_id.clone()]
        }
        AccountCommand::Remove { provider_id, label } => {
            vec!["remove".into(), provider_id.clone(), label.clone()]
        }
        AccountCommand::SetDefaultProvider(v) => vec![
            "default-provider".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetDefaultModel(v) => vec![
            "default-model".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetOpenAiTransport(v) => vec![
            "openai".into(),
            "transport".into(),
            v.clone().unwrap_or_else(|| "auto".into()),
        ],
        AccountCommand::SetOpenAiEffort(v) => vec![
            "openai".into(),
            "effort".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetOpenAiFast(v) => vec![
            "openai".into(),
            "fast".into(),
            if *v { "on" } else { "off" }.into(),
        ],
        AccountCommand::SetChatGptWeb(v) => vec![
            "openai".into(),
            "web".into(),
            if *v { "on" } else { "off" }.into(),
        ],
        AccountCommand::SetClaudeCodeCli { label, enabled } => vec![
            "claude".into(),
            "cli".into(),
            label.clone(),
            if *enabled { "on" } else { "off" }.into(),
        ],
        AccountCommand::SetCopilotPremium(v) => vec![
            "copilot".into(),
            "premium".into(),
            v.clone().unwrap_or_else(|| "normal".into()),
        ],
        AccountCommand::SetOpenAiCompatApiBase(v) => vec![
            "compat".into(),
            "api-base".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetOpenAiCompatApiKeyName(v) => vec![
            "compat".into(),
            "api-key-name".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetOpenAiCompatEnvFile(v) => vec![
            "compat".into(),
            "env-file".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        AccountCommand::SetOpenAiCompatDefaultModel(v) => vec![
            "compat".into(),
            "default-model".into(),
            v.clone().unwrap_or_else(|| "clear".into()),
        ],
        _ => return None,
    };
    Some(args)
}

pub(crate) async fn handle_ssh_usage_command_remote(
    _app: &mut App,
    input: &str,
    remote: &mut crate::tui::backend::RemoteConnection,
) -> anyhow::Result<bool> {
    if !crate::tui::is_ssh_remote() {
        return Ok(false);
    }
    let mut words = input.split_whitespace();
    let operation = match words.next() {
        Some("/usage") => "usage",
        Some("/reset") => "reset",
        _ => return Ok(false),
    };
    remote
        .runtime_command(
            "ssh_account",
            std::iter::once(operation.to_string())
                .chain(words.map(str::to_string))
                .collect(),
        )
        .await?;
    Ok(true)
}
