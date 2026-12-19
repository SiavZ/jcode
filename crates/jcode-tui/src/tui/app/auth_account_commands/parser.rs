// Purpose: Parse account verbs, failover choices, labels and settings and compare normalized commands.
// Invariants: Accept singular and plural command tokens only at boundaries and surface invalid values as command errors.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_provider_settings.rs
// └── crates/jcode-tui/src/tui/app/auth_types.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_command_unit_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// └── crates/jcode-tui/src/tui/app/auth_account_commands_tests.rs
use super::targets::{
    infer_account_provider, set_default_for_label, split_account_rename_target,
    use_in_window_for_label,
};
use super::*;

pub(super) fn parse_account_command(trimmed: &str) -> Option<Result<AccountCommand, String>> {
    let rest = trimmed
        .strip_prefix("/accounts")
        .or_else(|| trimmed.strip_prefix("/account"))?;
    if !rest.is_empty() && !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(Ok(AccountCommand::OpenOverlay {
            provider_filter: None,
        }));
    }

    let (first, remainder) = rest
        .split_once(char::is_whitespace)
        .map_or((rest, ""), |(first, remainder)| (first, remainder.trim()));

    match first {
        "doctor" => {
            return Some(Ok(AccountCommand::Doctor { provider_id: None }));
        }
        "list" | "ls" => {
            return Some(Ok(AccountCommand::OpenOverlay {
                provider_filter: None,
            }));
        }
        "switch" | "use" => {
            if remainder.is_empty() {
                return Some(Err("Usage: /accounts switch <label>".to_string()));
            }
            return Some(use_in_window_for_label(remainder));
        }
        // Must match before the provider-descriptor fallthrough below.
        "default" => {
            if remainder.is_empty() {
                return Some(Err(
                    "Usage: /accounts default <label>  (sets the default account for new windows)"
                        .to_string(),
                ));
            }
            return Some(set_default_for_label(remainder));
        }
        "unpin" => {
            return Some(parse_unpin(remainder));
        }
        "failover" => {
            return Some(parse_failover(remainder));
        }
        "add" | "login" => {
            if remainder.is_empty() {
                return Some(Ok(AccountCommand::ChooseAddProvider));
            }
            let (provider, label) = remainder
                .split_once(char::is_whitespace)
                .map_or((remainder, None), |(provider, label)| {
                    (provider, Some(label.trim().to_string()))
                });
            let Some(provider) = resolve_account_provider_descriptor(provider) else {
                return Some(Err("Usage: /accounts add <provider> [label]".to_string()));
            };
            return Some(Ok(AccountCommand::Add {
                provider_id: provider.id.to_string(),
                label,
            }));
        }
        "remove" | "rm" | "delete" => {
            if remainder.is_empty() {
                return Some(Err("Usage: /accounts remove <label>".to_string()));
            }
            return Some(
                infer_account_provider(remainder)
                    .map(|(provider_id, label)| AccountCommand::Remove { provider_id, label }),
            );
        }
        "rename" => {
            let (label, new_label) = split_account_rename_target(remainder, None);
            if label.is_empty() {
                return Some(Err("Usage: /accounts rename <label> [new name]".to_string()));
            }
            return Some(infer_account_provider(&label).map(|(provider_id, label)| {
                AccountCommand::Rename {
                    provider_id,
                    label,
                    new_label,
                }
            }));
        }
        "reauth" | "reauthenticate" | "refresh" => {
            if remainder.is_empty() {
                return Some(Err("Usage: /accounts reauth <label>".to_string()));
            }
            return Some(
                infer_account_provider(remainder).map(|(provider_id, label)| {
                    AccountCommand::Reauthenticate { provider_id, label }
                }),
            );
        }
        "replace" => {
            if remainder.is_empty() {
                return Some(Err("Usage: /accounts replace <label>".to_string()));
            }
            return Some(
                infer_account_provider(remainder)
                    .map(|(provider_id, label)| AccountCommand::Replace { provider_id, label }),
            );
        }
        "default-provider" => {
            if remainder.is_empty() {
                return Some(Err(
                    "Usage: /accounts default-provider <claude|openai|copilot|gemini|openrouter|auto>"
                        .to_string(),
                ));
            }
            return Some(Ok(AccountCommand::SetDefaultProvider(
                normalize_clearish_value(remainder),
            )));
        }
        "default-model" => {
            if remainder.is_empty() {
                return Some(Err(
                    "Usage: /accounts default-model <model|clear>".to_string()
                ));
            }
            return Some(Ok(AccountCommand::SetDefaultModel(
                normalize_clearish_value(remainder),
            )));
        }
        _ => {}
    }

    if let Some(provider) = resolve_account_provider_descriptor(first) {
        let provider_id = provider.id.to_string();
        if remainder.is_empty() {
            return Some(Ok(AccountCommand::OpenOverlay {
                provider_filter: Some(provider_id),
            }));
        }

        let (subcommand, value) = remainder
            .split_once(char::is_whitespace)
            .map_or((remainder, ""), |(command, value)| (command, value.trim()));

        let parsed = match subcommand {
            "doctor" => AccountCommand::Doctor {
                provider_id: Some(provider.id.to_string()),
            },
            "list" | "ls" => AccountCommand::OpenOverlay {
                provider_filter: Some(provider.id.to_string()),
            },
            "settings" => AccountCommand::ShowSettings {
                provider_id: provider.id.to_string(),
            },
            "login" if !value.is_empty() => AccountCommand::Add {
                provider_id: provider.id.to_string(),
                label: Some(value.to_string()),
            },
            "login" => AccountCommand::Login {
                provider_id: provider.id.to_string(),
            },
            "status" if provider.id == "jcode" => AccountCommand::JcodeStatus,
            "manage" if provider.id == "jcode" => AccountCommand::JcodeManage,
            "logout" if provider.id == "jcode" => AccountCommand::JcodeLogout,
            "add" => AccountCommand::Add {
                provider_id: provider.id.to_string(),
                label: (!value.is_empty()).then(|| value.to_string()),
            },
            "reauth" | "reauthenticate" | "refresh" => {
                if value.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} reauth <label>",
                        provider.id
                    )));
                }
                AccountCommand::Reauthenticate {
                    provider_id: provider.id.to_string(),
                    label: value.to_string(),
                }
            }
            "replace" => {
                if value.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} replace <label>",
                        provider.id
                    )));
                }
                AccountCommand::Replace {
                    provider_id: provider.id.to_string(),
                    label: value.to_string(),
                }
            }
            "rename" => {
                let (label, new_label) = split_account_rename_target(value, Some(provider.id));
                if label.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} rename <label> [new name]",
                        provider.id
                    )));
                }
                AccountCommand::Rename {
                    provider_id: provider.id.to_string(),
                    label,
                    new_label,
                }
            }
            "switch" | "use" => {
                if value.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} switch <label>",
                        provider.id
                    )));
                }
                AccountCommand::UseInWindow {
                    provider_id: provider.id.to_string(),
                    label: value.to_string(),
                }
            }
            "default" if provider.id == "claude-code" => {
                return Some(Err(format!(
                    "The default Claude Code instance is [provider.claude_code].default_instance in config.toml (currently {}). Use /accounts claude-code switch <instance> for this window.",
                    crate::auth::claude_code::default_instance_id()
                )));
            }
            "default" if matches!(provider.id, "claude" | "openai") => {
                if value.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} default <label>",
                        provider.id
                    )));
                }
                AccountCommand::SetDefault {
                    provider_id: provider.id.to_string(),
                    label: value.to_string(),
                }
            }
            "unpin" if matches!(provider.id, "claude" | "openai" | "claude-code") => {
                AccountCommand::Unpin {
                    provider_id: Some(provider.id.to_string()),
                }
            }
            "remove" | "rm" | "delete" => {
                if value.is_empty() {
                    return Some(Err(format!(
                        "Usage: /accounts {} remove <label>",
                        provider.id
                    )));
                }
                AccountCommand::Remove {
                    provider_id: provider.id.to_string(),
                    label: value.to_string(),
                }
            }
            "transport" if provider.id == "openai" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai transport <auto|https|websocket>".to_string(),
                    ));
                }
                AccountCommand::SetOpenAiTransport(normalize_clearish_value(value))
            }
            "effort" if provider.id == "openai" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai effort <none|minimal|low|medium|high|xhigh|max|clear>"
                            .to_string(),
                    ));
                }
                AccountCommand::SetOpenAiEffort(normalize_clearish_value(value))
            }
            "cli" | "claude-code" if provider.id == "claude" => {
                return Some(parse_claude_code_cli(value));
            }
            "fast" if provider.id == "openai" => match value.to_ascii_lowercase().as_str() {
                "on" => AccountCommand::SetOpenAiFast(true),
                "off" => AccountCommand::SetOpenAiFast(false),
                _ => {
                    return Some(Err("Usage: /accounts openai fast <on|off>".to_string()));
                }
            },
            "web" if provider.id == "openai" => match value.to_ascii_lowercase().as_str() {
                "on" => AccountCommand::SetChatGptWeb(true),
                "off" => AccountCommand::SetChatGptWeb(false),
                _ => {
                    return Some(Err("Usage: /accounts openai web <on|off>".to_string()));
                }
            },
            "premium" if provider.id == "copilot" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts copilot premium <normal|one|zero>".to_string()
                    ));
                }
                AccountCommand::SetCopilotPremium(normalize_normal_mode_value(value))
            }
            "api-base" if provider.id == "openai-compatible" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai-compatible api-base <url|clear>".to_string(),
                    ));
                }
                AccountCommand::SetOpenAiCompatApiBase(normalize_clearish_value(value))
            }
            "api-key-name" if provider.id == "openai-compatible" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai-compatible api-key-name <ENV_VAR|clear>"
                            .to_string(),
                    ));
                }
                AccountCommand::SetOpenAiCompatApiKeyName(normalize_clearish_value(value))
            }
            "env-file" if provider.id == "openai-compatible" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai-compatible env-file <file.env|clear>".to_string(),
                    ));
                }
                AccountCommand::SetOpenAiCompatEnvFile(normalize_clearish_value(value))
            }
            "default-model" if provider.id == "openai-compatible" => {
                if value.is_empty() {
                    return Some(Err(
                        "Usage: /accounts openai-compatible default-model <model|clear>"
                            .to_string(),
                    ));
                }
                AccountCommand::SetOpenAiCompatDefaultModel(normalize_clearish_value(value))
            }
            other => {
                if matches!(provider.id, "claude" | "openai" | "claude-code") {
                    return Some(Ok(AccountCommand::UseInWindow {
                        provider_id: provider.id.to_string(),
                        label: remainder.to_string(),
                    }));
                }
                return Some(Err(format!(
                    "Unknown /accounts {} subcommand '{}'. Try /accounts {} settings or /accounts {} login.",
                    provider.id, other, provider.id, provider.id
                )));
            }
        };

        return Some(Ok(parsed));
    }

    Some(use_in_window_for_label(rest))
}

pub(crate) fn requests_account_center(input: &str) -> bool {
    matches!(
        parse_account_command(input.trim()),
        Some(Ok(AccountCommand::OpenOverlay { .. }))
    )
}

fn parse_unpin(value: &str) -> Result<AccountCommand, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "all" => Ok(AccountCommand::Unpin { provider_id: None }),
        other => match jcode_provider_core::AccountProviderKind::from_key(other) {
            Some(kind) => Ok(AccountCommand::Unpin {
                provider_id: Some(kind.key().to_string()),
            }),
            None => Err("Usage: /accounts unpin [claude|openai|claude-code]".to_string()),
        },
    }
}

fn parse_failover(value: &str) -> Result<AccountCommand, String> {
    use super::super::auth_types::AccountFailoverMode;
    Ok(AccountCommand::Failover(
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "status" => AccountFailoverMode::Status,
            "on" | "enable" | "true" => AccountFailoverMode::On,
            "off" | "disable" | "false" => AccountFailoverMode::Off,
            "default" | "auto" | "clear" => AccountFailoverMode::Default,
            _ => return Err("Usage: /accounts failover [on|off|default|status]".to_string()),
        },
    ))
}

/// True when both inputs are valid `/accounts` commands with the same action,
/// so a differently spelled suggestion need not replace what was typed.
pub(crate) fn same_account_command(input: &str, suggestion: &str) -> bool {
    match (
        parse_account_command(input),
        parse_account_command(suggestion),
    ) {
        (Some(Ok(typed)), Some(Ok(suggested))) => format!("{typed:?}") == format!("{suggested:?}"),
        _ => false,
    }
}

fn normalize_clearish_value(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || matches!(trimmed, "clear" | "unset" | "none" | "auto") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn normalize_normal_mode_value(value: &str) -> Option<String> {
    let trimmed = value.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "" | "normal" | "clear" | "unset" => None,
        "one" | "zero" => Some(trimmed),
        _ => Some(trimmed),
    }
}
