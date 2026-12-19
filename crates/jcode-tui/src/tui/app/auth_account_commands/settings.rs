// Purpose: Persist default routes, OpenAI transport and effort, web options and compatible profile overrides.
// Invariants: Report save failures and refresh the affected runtime configuration after changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/settings.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/backend/settings.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// └── crates/jcode-tui/src/tui/app/model_context_commands.rs
use super::*;

pub(super) fn save_default_provider_setting(app: &mut App, provider: Option<&str>) {
    let normalized = provider.map(|provider| provider.trim().to_ascii_lowercase());
    let provider = match normalized.as_deref() {
        None => None,
        Some("auto") => None,
        Some("claude" | "openai" | "copilot" | "gemini" | "openrouter") => normalized,
        // Accept the dual-auth credential spellings too (`anthropic-api`,
        // `claude-api`, `openai-api`, `claude-oauth`, ...). These are the same
        // values the model picker's "set default" path writes, and startup now
        // honors them as a routing + OAuth-vs-API decision. Rejecting them here
        // was itself an inconsistency: the picker could save a default the
        // `/accounts` command refused to set.
        Some(other) if jcode_provider_core::AuthRoute::parse(other).is_some() => normalized,
        Some(other) => {
            app.push_display_message(DisplayMessage::error(format!(
                "Unsupported default provider {}. Use claude, openai, anthropic-api, openai-api, copilot, gemini, openrouter, or auto.",
                other
            )));
            return;
        }
    };
    match crate::config::Config::set_default_provider(provider.as_deref()) {
        Ok(()) => {
            let label = provider.as_deref().unwrap_or("auto");
            app.set_status_notice(format!("Default provider: {}", label));
            app.push_display_message(DisplayMessage::system(format!(
                "Saved default provider: {}. This affects future sessions.",
                label
            )));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save default provider: {}",
            err
        ))),
    }
}

pub(super) fn save_default_model_setting(app: &mut App, model: Option<&str>) {
    match crate::config::Config::set_default_model_only(model) {
        Ok(()) => {
            let label = model.unwrap_or("(provider default)");
            app.set_status_notice(format!("Default model: {}", label));
            app.push_display_message(DisplayMessage::system(format!(
                "Saved default model: {}. This affects future sessions.",
                label
            )));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save default model: {}",
            err
        ))),
    }
}

pub(super) fn save_openai_transport_setting_local(app: &mut App, value: Option<&str>) {
    let value = value.unwrap_or("auto");
    if !matches!(value, "auto" | "https" | "websocket") {
        app.push_display_message(DisplayMessage::error(
            "OpenAI transport must be auto, https, or websocket.".to_string(),
        ));
        return;
    }
    match crate::config::Config::set_openai_transport(Some(value)) {
        Ok(()) => {
            let _ = app.provider.set_transport(value);
            app.set_status_notice(format!("Transport: {}", value));
            app.push_display_message(DisplayMessage::system(format!(
                "Saved OpenAI transport preference: {}.",
                value
            )));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save OpenAI transport: {}",
            err
        ))),
    }
}

pub(super) fn save_openai_effort_setting_local(app: &mut App, value: Option<&str>) {
    if let Some(value) = value
        && !matches!(
            value,
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
        )
    {
        app.push_display_message(DisplayMessage::error(
            "OpenAI effort must be one of none, minimal, low, medium, high, xhigh, or max."
                .to_string(),
        ));
        return;
    }
    if let Some(value) = value
        && let Err(err) = app.provider.set_reasoning_effort(value)
    {
        app.push_display_message(DisplayMessage::error(format!(
            "Failed to set OpenAI effort: {}",
            err
        )));
        return;
    }
    match crate::config::Config::set_openai_reasoning_effort(value) {
        Ok(()) => {
            let label = value.unwrap_or("(provider default)");
            app.set_status_notice(format!("Effort: {}", label));
            app.push_display_message(DisplayMessage::system(format!(
                "Saved OpenAI reasoning effort: {}.",
                label
            )));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save OpenAI effort: {}",
            err
        ))),
    }
}

pub(crate) fn save_openai_fast_setting_local(app: &mut App, enabled: bool) {
    // Persist an explicit "off" instead of clearing the key. `None` serializes
    // by removing `openai_service_tier` from config.toml entirely, which made
    // "/fast default off" look like it never saved anything (issue #506). The
    // OpenAI runtime already treats "off" as disabling the tier.
    let value = if enabled { "priority" } else { "off" };
    match crate::config::Config::set_openai_service_tier(Some(value)) {
        Ok(()) => {
            let _ = app.provider.set_service_tier(value);
            let label = if enabled { "on" } else { "off" };
            app.set_status_notice(format!("Fast mode: {}", label));
            app.push_display_message(DisplayMessage::system(format!(
                "Saved OpenAI fast mode: {}.",
                label
            )));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save OpenAI fast mode: {}",
            err
        ))),
    }
}

pub(crate) fn save_chatgpt_web_setting_local(app: &mut App, enabled: bool) {
    match crate::provider::chatgpt_web_instance::set_enabled(enabled) {
        Ok(()) => {
            let label = if enabled { "on" } else { "off" };
            app.set_status_notice(format!("ChatGPT web models: {label}"));
            app.push_display_message(DisplayMessage::system(if enabled {
                "Saved ChatGPT web models: on. jcode may now start its private browser for [web] models. Sign in once with `jcode browser chatgpt-login`.".to_string()
            } else {
                "Saved ChatGPT web models: off. jcode will not start its private browser, and [web] models are hidden.".to_string()
            }));
        }
        Err(err) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to save ChatGPT web models setting: {err}"
        ))),
    }
}

#[derive(Clone, Copy)]
pub(super) enum OpenAiCompatSetting {
    ApiBase,
    ApiKeyName,
    EnvFile,
    DefaultModel,
}

pub(super) fn save_openai_compat_setting(
    app: &mut App,
    setting: OpenAiCompatSetting,
    value: Option<&str>,
) {
    let old = crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    );
    let current_key =
        crate::provider_catalog::load_api_key_from_env_or_config(&old.api_key_env, &old.env_file);
    let (env_key, normalized_value) = match setting {
        OpenAiCompatSetting::ApiBase => {
            let normalized = match value {
                Some(value) => match crate::provider_catalog::normalize_api_base(value) {
                    Some(value) => Some(value),
                    None => {
                        app.push_display_message(DisplayMessage::error(
                            "OpenAI-compatible API base must be https://..., or http:// with a localhost/.local name or a bare IP address."
                                .to_string(),
                        ));
                        return;
                    }
                },
                None => None,
            };
            ("JCODE_OPENAI_COMPAT_API_BASE", normalized)
        }
        OpenAiCompatSetting::ApiKeyName => {
            if let Some(value) = value
                && !crate::provider_catalog::is_safe_env_key_name(value)
            {
                app.push_display_message(DisplayMessage::error(
                    "API key variable must be uppercase letters, digits, and underscores only."
                        .to_string(),
                ));
                return;
            }
            (
                "JCODE_OPENAI_COMPAT_API_KEY_NAME",
                value.map(ToString::to_string),
            )
        }
        OpenAiCompatSetting::EnvFile => {
            if let Some(value) = value
                && !crate::provider_catalog::is_safe_env_file_name(value)
            {
                app.push_display_message(DisplayMessage::error(
                    "Env file must be a simple file name like groq.env.".to_string(),
                ));
                return;
            }
            (
                "JCODE_OPENAI_COMPAT_ENV_FILE",
                value.map(ToString::to_string),
            )
        }
        OpenAiCompatSetting::DefaultModel => (
            "JCODE_OPENAI_COMPAT_DEFAULT_MODEL",
            value.map(ToString::to_string),
        ),
    };

    if let Err(err) = crate::provider_catalog::save_env_value_to_env_file(
        env_key,
        crate::provider_catalog::OPENAI_COMPAT_PROFILE.env_file,
        normalized_value.as_deref(),
    ) {
        app.push_display_message(DisplayMessage::error(format!(
            "Failed to save OpenAI-compatible setting: {}",
            err
        )));
        return;
    }

    let new = crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    );
    if let Some(key) = current_key
        && (old.api_key_env != new.api_key_env || old.env_file != new.env_file)
        && crate::provider_catalog::save_named_api_key(&new.env_file, &new.api_key_env, &key)
            .is_err()
    {
        crate::logging::warn("Failed to migrate OpenAI-compatible API key to new source");
    }
    crate::auth::AuthStatus::invalidate_cache();
    let label = match setting {
        OpenAiCompatSetting::ApiBase => format!("API base → {}", new.api_base),
        OpenAiCompatSetting::ApiKeyName => format!("API key variable → {}", new.api_key_env),
        OpenAiCompatSetting::EnvFile => format!("Env file → {}", new.env_file),
        OpenAiCompatSetting::DefaultModel => format!(
            "Default model hint → {}",
            new.default_model.as_deref().unwrap_or("(unset)")
        ),
    };
    app.set_status_notice(label.clone());
    app.push_display_message(DisplayMessage::system(format!(
        "Saved OpenAI-compatible setting: {}.",
        label
    )));
}
