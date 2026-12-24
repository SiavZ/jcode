// Purpose: Find which providers have usable credentials when no provider was chosen.
// Invariants: Detection never asks for consent and never signs in.
// Outbound module/file tree:
// src/cli/provider_init/auto_detection.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
use anyhow::Result;

use crate::auth;
use crate::provider;
use crate::provider_catalog::apply_openai_compatible_profile_env;

pub(super) struct AutoProviderAvailability {
    pub(super) auth_status: auth::AuthStatus,
    pub(super) has_claude: bool,
    pub(super) has_openai: bool,
    pub(super) has_copilot: bool,
    pub(super) has_antigravity: bool,
    pub(super) has_gemini: bool,
    pub(super) has_cursor: bool,
    pub(super) has_openrouter: bool,
}

impl AutoProviderAvailability {
    pub(super) fn has_any_provider(&self) -> bool {
        self.has_claude
            || self.has_openai
            || self.has_copilot
            || self.has_antigravity
            || self.has_gemini
            || self.has_cursor
            || self.has_openrouter
    }
}

pub(super) fn maybe_enable_compat_provider_for_auto() -> Result<bool> {
    let cfg = crate::config::config();
    if let Some(default_provider) = cfg
        .provider
        .default_provider
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if let Some(profile) =
            crate::provider_catalog::resolve_openai_compatible_profile_selection(default_provider)
        {
            apply_openai_compatible_profile_env(Some(profile));
            return Ok(provider::openrouter::has_credentials());
        }

        if cfg.providers.contains_key(default_provider) {
            crate::provider_catalog::apply_named_provider_profile_env_from_config(
                default_provider,
                cfg,
            )?;
            return Ok(provider::openrouter::has_credentials());
        }
    }

    // No usable [provider] default: enable the first configured OpenAI-compatible
    // profile (deepseek, xiaomi-mimo, ...) so `--provider auto` notices direct
    // compat credentials instead of booting an empty deferred-auth MultiProvider.
    if let Some(profile) = crate::provider_catalog::openai_compatible_profiles()
        .iter()
        .copied()
        .find(|profile| crate::provider_catalog::openai_compatible_profile_is_configured(*profile))
    {
        apply_openai_compatible_profile_env(Some(profile));
        return Ok(provider::openrouter::has_credentials());
    }

    Ok(false)
}

pub(super) async fn detect_auto_provider_flags() -> AutoProviderAvailability {
    // An exec-based daemon reload inherits this one-shot, non-secret snapshot
    // from its predecessor. Consuming it avoids repeating credential discovery
    // on the reload critical path while ensuring later processes cannot reuse it.
    let auth_status = jcode_env::var("JCODE_RELOAD_AUTH_STATUS")
        .ok()
        .and_then(|snapshot| {
            crate::env::remove_var("JCODE_RELOAD_AUTH_STATUS");
            serde_json::from_str::<auth::AuthStatus>(&snapshot).ok()
        })
        .unwrap_or_else(auth::AuthStatus::check_fast);
    AutoProviderAvailability {
        has_claude: auth_status.anthropic.has_oauth || auth_status.anthropic.has_api_key,
        has_openai: auth_status.openai_has_oauth || auth_status.openai_has_api_key,
        has_copilot: auth_status.copilot_has_api_token,
        has_antigravity: auth::antigravity::official_cli_available(),
        has_gemini: auth_status.gemini == auth::AuthState::Available,
        has_cursor: auth_status.cursor == auth::AuthState::Available,
        has_openrouter: auth_status.openrouter == auth::AuthState::Available,
        auth_status,
    }
}
