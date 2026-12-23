// Purpose: Report provider diagnostics and validate compatible endpoints, environment names and saved overrides.
// Invariants: Preserve credentials across supported setting changes and invalidate auth status after persistence.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_accounts/settings.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_accounts/settings.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// └── crates/jcode-app-core/src/server/runtime_ssh_accounts/tests.rs
use anyhow::{Result, bail};

pub(super) fn clear(value: &str) -> Option<&str> {
    (!matches!(value, "clear" | "unset" | "auto")).then_some(value)
}

pub(super) fn doctor(provider: Option<&str>) -> Result<String> {
    let status = crate::auth::AuthStatus::check_fast();
    let providers = match provider {
        Some(id) => vec![
            crate::provider_catalog::resolve_login_provider(id)
                .ok_or_else(|| anyhow::anyhow!("Unknown provider"))?,
        ],
        None => crate::provider_catalog::auth_status_login_providers().to_vec(),
    };
    let mut lines = vec!["Authentication on runtime host (read-only)".to_string()];
    for provider in providers {
        let assessment = status.assessment_for_provider(provider);
        // Only typed state and locally generated recommendations. Never return credential payloads.
        lines.push(format!(
            "{}: {:?} ({})",
            provider.display_name,
            assessment.state,
            assessment.health_summary()
        ));
        lines.extend(crate::auth::doctor::recommended_actions(
            provider,
            &assessment,
            None,
        ));
    }
    Ok(lines.join("\n"))
}

pub(super) fn settings(provider: &str) -> Result<String> {
    if crate::provider_catalog::resolve_login_provider(provider).is_none() {
        bail!("Unknown provider")
    }
    let cfg = crate::config::Config::load();
    let mut lines = vec![
        format!("{provider} settings on runtime host"),
        format!(
            "Default provider: {}",
            cfg.provider.default_provider.as_deref().unwrap_or("auto")
        ),
        format!(
            "Default model: {}",
            cfg.provider
                .default_model
                .as_deref()
                .unwrap_or("(provider default)")
        ),
    ];
    match provider {
        "openai" => lines.extend([
            format!(
                "Transport: {}",
                cfg.provider.openai_transport.as_deref().unwrap_or("auto")
            ),
            format!(
                "Reasoning effort: {}",
                cfg.provider
                    .openai_reasoning_effort
                    .as_deref()
                    .unwrap_or("(provider default)")
            ),
            format!(
                "Fast: {}",
                cfg.provider.openai_service_tier.as_deref().unwrap_or("off")
            ),
            format!(
                "ChatGPT web models: {}",
                if cfg.provider.chatgpt_web_enabled {
                    "on"
                } else {
                    "off"
                }
            ),
        ]),
        "copilot" => lines.push(format!(
            "Premium: {}",
            cfg.provider.copilot_premium.as_deref().unwrap_or("normal")
        )),
        "openai-compatible" => {
            let compat = crate::provider_catalog::resolve_openai_compatible_profile(
                crate::provider_catalog::OPENAI_COMPAT_PROFILE,
            );
            lines.push(format!("API key variable: {}", compat.api_key_env));
            lines.push(format!("Env filename: {}", compat.env_file));
            lines.push(format!(
                "Default model hint: {}",
                compat.default_model.as_deref().unwrap_or("(unset)")
            ));
            lines.push("API base is configured on the runtime host. Use /account openai-compatible api-base <url|clear> to change it.".into());
        }
        _ => {}
    }
    Ok(lines.join("\n"))
}

pub(super) fn save_compat(setting: &str, raw: &str) -> Result<String> {
    let value = clear(raw);
    let old = crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    );
    let key =
        crate::provider_catalog::load_api_key_from_env_or_config(&old.api_key_env, &old.env_file);
    let (name, value) = match setting {
        "api-base" => (
            "JCODE_OPENAI_COMPAT_API_BASE",
            match value {
                Some(value) => Some(
                    crate::provider_catalog::normalize_api_base(value).ok_or_else(|| {
                        anyhow::anyhow!("API base must use HTTPS or localhost HTTP")
                    })?,
                ),
                None => None,
            },
        ),
        "api-key-name" => {
            if value.is_some_and(|v| !crate::provider_catalog::is_safe_env_key_name(v)) {
                bail!("Invalid API key variable name")
            }
            (
                "JCODE_OPENAI_COMPAT_API_KEY_NAME",
                value.map(str::to_string),
            )
        }
        "env-file" => {
            if value.is_some_and(|v| !crate::provider_catalog::is_safe_env_file_name(v)) {
                bail!("Env file must be a simple filename")
            }
            ("JCODE_OPENAI_COMPAT_ENV_FILE", value.map(str::to_string))
        }
        "default-model" => (
            "JCODE_OPENAI_COMPAT_DEFAULT_MODEL",
            value.map(str::to_string),
        ),
        _ => bail!("Unsupported compatible-provider setting"),
    };
    crate::provider_catalog::save_env_value_to_env_file(
        name,
        crate::provider_catalog::OPENAI_COMPAT_PROFILE.env_file,
        value.as_deref(),
    )?;
    let new = crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    );
    if let Some(key) = key
        && (old.api_key_env != new.api_key_env || old.env_file != new.env_file)
    {
        crate::provider_catalog::save_named_api_key(&new.env_file, &new.api_key_env, &key)?;
    }
    crate::auth::AuthStatus::invalidate_cache();
    Ok("Saved OpenAI-compatible preference on runtime host. Credentials were not returned.".into())
}
