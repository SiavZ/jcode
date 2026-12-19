// Purpose: Sign out one provider or all configured providers and summarize credential cleanup.
// Invariants: Use the provider-specific store and preserve per-provider failures in the result.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn start_logout_provider(
        &mut self,
        provider: crate::provider_catalog::LoginProviderDescriptor,
    ) {
        use crate::provider_catalog::LoginProviderTarget;

        if matches!(provider.target, LoginProviderTarget::Jcode) {
            self.start_jcode_account_logout();
            return;
        }

        let result: anyhow::Result<String> = (|| match provider.target {
            LoginProviderTarget::Jcode => unreachable!("handled above"),
            LoginProviderTarget::Claude => {
                let removed = crate::auth::claude::clear_accounts()?;
                Ok(format!("Logged out of {} Anthropic account(s).", removed))
            }
            LoginProviderTarget::ClaudeApiKey => {
                Self::clear_api_key_login("ANTHROPIC_API_KEY", "anthropic.env")?;
                Ok("Logged out of Anthropic API key.".to_string())
            }
            LoginProviderTarget::OpenAi => {
                let removed = crate::auth::codex::clear_accounts()?;
                Ok(format!("Logged out of {} OpenAI account(s).", removed))
            }
            LoginProviderTarget::OpenAiApiKey => {
                Self::clear_api_key_login("OPENAI_API_KEY", "openai.env")?;
                Ok("Logged out of OpenAI API key.".to_string())
            }
            LoginProviderTarget::OpenRouter => {
                Self::clear_api_key_login("OPENROUTER_API_KEY", "openrouter.env")?;
                Ok("Logged out of OpenRouter API key.".to_string())
            }
            LoginProviderTarget::Bedrock => {
                Self::clear_api_key_login(
                    crate::provider::bedrock::API_KEY_ENV,
                    crate::provider::bedrock::ENV_FILE,
                )?;
                Ok("Logged out of Bedrock API key.".to_string())
            }
            LoginProviderTarget::Azure => {
                Self::clear_api_key_login(
                    crate::auth::azure::API_KEY_ENV,
                    crate::auth::azure::ENV_FILE,
                )?;
                crate::provider_catalog::save_env_value_to_env_file(
                    crate::auth::azure::USE_ENTRA_ENV,
                    crate::auth::azure::ENV_FILE,
                    None,
                )?;
                Ok("Logged out of Azure OpenAI API key / Entra configuration.".to_string())
            }
            LoginProviderTarget::OpenAiCompatible(profile) => {
                // Native Muse subscription credentials live in auth::muse's own
                // JSON store, not in profile env files; clear them there.
                if auth_muse::is_muse_subscription_profile(profile) {
                    auth_muse::logout_provider()
                } else {
                    let resolved =
                        crate::provider_catalog::resolve_openai_compatible_profile(profile);
                    Self::clear_api_key_login(&resolved.api_key_env, &resolved.env_file)?;
                    crate::provider_catalog::save_env_value_to_env_file(
                        crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
                        &resolved.env_file,
                        None,
                    )?;
                    Ok(format!("Logged out of {} API key.", resolved.display_name))
                }
            }
            LoginProviderTarget::Cursor => {
                crate::auth::cursor::clear_api_key()?;
                Ok("Logged out of Cursor API key.".to_string())
            }
            LoginProviderTarget::Gemini => {
                crate::auth::gemini::clear_tokens()?;
                Ok("Logged out of Gemini.".to_string())
            }
            _ => Ok(format!(
                "Logout for {} is not automated yet. Remove its saved API key or external CLI session from /accounts {} settings.",
                provider.display_name, provider.id
            )),
        })();

        match result {
            Ok(message) => {
                crate::auth::AuthStatus::invalidate_cache();
                self.push_display_message(DisplayMessage::system(message));
                self.set_status_notice(format!("Logout: {}", provider.display_name));
            }
            Err(err) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to log out of {}: {}",
                    provider.display_name, err
                )));
                self.set_status_notice("Logout failed");
            }
        }
    }

    pub(in crate::tui::app) fn start_logout_all(&mut self) {
        let mut summary: Vec<String> = Vec::new();
        let mut errors: Vec<String> = Vec::new();

        match crate::auth::claude::clear_accounts() {
            Ok(removed) if removed > 0 => summary.push(format!("{} Anthropic account(s)", removed)),
            Ok(_) => {}
            Err(err) => errors.push(format!("Anthropic: {}", err)),
        }
        match crate::auth::codex::clear_accounts() {
            Ok(removed) if removed > 0 => summary.push(format!("{} OpenAI account(s)", removed)),
            Ok(_) => {}
            Err(err) => errors.push(format!("OpenAI: {}", err)),
        }

        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "jcode subscription API key",
            crate::subscription_catalog::JCODE_API_KEY_ENV,
            crate::subscription_catalog::JCODE_ENV_FILE,
        );
        for env_key in [
            crate::subscription_catalog::JCODE_API_BASE_ENV,
            crate::subscription_catalog::JCODE_ACCOUNT_ID_ENV,
            crate::subscription_catalog::JCODE_ACCOUNT_EMAIL_ENV,
            crate::subscription_catalog::JCODE_TIER_ENV,
        ] {
            if let Err(err) = crate::provider_catalog::save_env_value_to_env_file(
                env_key,
                crate::subscription_catalog::JCODE_ENV_FILE,
                None,
            ) {
                errors.push(format!("jcode subscription {}: {}", env_key, err));
            }
        }

        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "Anthropic API key",
            "ANTHROPIC_API_KEY",
            "anthropic.env",
        );
        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "OpenAI API key",
            "OPENAI_API_KEY",
            "openai.env",
        );
        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "OpenRouter API key",
            "OPENROUTER_API_KEY",
            "openrouter.env",
        );
        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "Bedrock API key",
            crate::provider::bedrock::API_KEY_ENV,
            crate::provider::bedrock::ENV_FILE,
        );
        Self::clear_api_key_logout_summary(
            &mut summary,
            &mut errors,
            "Azure OpenAI API key",
            crate::auth::azure::API_KEY_ENV,
            crate::auth::azure::ENV_FILE,
        );
        if let Err(err) = crate::provider_catalog::save_env_value_to_env_file(
            crate::auth::azure::USE_ENTRA_ENV,
            crate::auth::azure::ENV_FILE,
            None,
        ) {
            errors.push(format!("Azure OpenAI Entra config: {}", err));
        }
        for profile in crate::provider_catalog::openai_compatible_profiles() {
            // Native Muse subscription credentials live in auth::muse's own JSON
            // store, not in a profile env file; clear them there instead of the
            // generic API-key path.
            if auth_muse::is_muse_subscription_profile(*profile) {
                auth_muse::logout_all(&mut summary, &mut errors);
                continue;
            }
            let resolved = crate::provider_catalog::resolve_openai_compatible_profile(*profile);
            Self::clear_api_key_logout_summary(
                &mut summary,
                &mut errors,
                &format!("{} API key", resolved.display_name),
                &resolved.api_key_env,
                &resolved.env_file,
            );
            if let Err(err) = crate::provider_catalog::save_env_value_to_env_file(
                crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
                &resolved.env_file,
                None,
            ) {
                errors.push(format!(
                    "{} local endpoint config: {}",
                    resolved.display_name, err
                ));
            }
        }
        let cursor_configured = crate::auth::cursor::load_api_key().is_ok();
        match crate::auth::cursor::clear_api_key() {
            Ok(()) if cursor_configured => summary.push("Cursor API key".to_string()),
            Ok(()) => {}
            Err(err) => errors.push(format!("Cursor API key: {}", err)),
        }
        match crate::auth::gemini::clear_tokens() {
            Ok(()) => summary.push("Gemini".to_string()),
            Err(err) => errors.push(format!("Gemini: {}", err)),
        }

        crate::auth::AuthStatus::invalidate_cache();

        let message = if summary.is_empty() {
            "No automated logins to clear.".to_string()
        } else {
            format!("Logged out of: {}.", summary.join(", "))
        };
        self.push_display_message(DisplayMessage::system(message));

        if errors.is_empty() {
            self.set_status_notice("Logout: all providers");
        } else {
            self.push_display_message(DisplayMessage::error(format!(
                "Some logouts failed: {}",
                errors.join("; ")
            )));
            self.set_status_notice("Logout: completed with errors");
        }
    }

    pub(super) fn clear_api_key_login(env_key: &str, env_file: &str) -> anyhow::Result<()> {
        crate::provider_catalog::save_env_value_to_env_file(env_key, env_file, None)
    }

    fn clear_api_key_logout_summary(
        summary: &mut Vec<String>,
        errors: &mut Vec<String>,
        label: &str,
        env_key: &str,
        env_file: &str,
    ) {
        let configured =
            crate::provider_catalog::load_env_value_from_env_or_config(env_key, env_file).is_some();
        match Self::clear_api_key_login(env_key, env_file) {
            Ok(()) if configured => summary.push(label.to_string()),
            Ok(()) => {}
            Err(err) => errors.push(format!("{}: {}", label, err)),
        }
    }
}
