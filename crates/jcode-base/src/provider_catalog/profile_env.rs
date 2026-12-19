// Purpose: Apply compatible and named provider settings to runtime transport and catalog requests.
// Invariants: Clear conflicting transport settings and honor the named profile lock unless explicitly forced.
// Outbound module/file tree:
// crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/provider_catalog/static_models.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog_tests.rs
// ├── crates/jcode-base/src/provider_catalog_tests/credentials.rs
// ├── crates/jcode-base/src/provider_catalog_tests/login.rs
// ├── crates/jcode-base/src/provider_catalog_tests/models.rs
// └── crates/jcode-base/src/usage/api_keys.rs
use super::*;

pub fn apply_openai_compatible_profile_env(profile: Option<OpenAiCompatibleProfile>) {
    apply_openai_compatible_profile_env_impl(profile, true);
}

pub fn force_apply_openai_compatible_profile_env(profile: Option<OpenAiCompatibleProfile>) {
    apply_openai_compatible_profile_env_impl(profile, false);
}

/// Whether an OpenAI-compatible API base points at Anthropic's API host.
pub fn api_base_is_anthropic(api_base: &str) -> bool {
    api_base.to_ascii_lowercase().contains("api.anthropic.com")
}

pub const ANTHROPIC_VERSION_HEADER_VALUE: &str = "2023-06-01";

/// Apply the authentication headers required for an OpenAI-compatible request.
///
/// Anthropic's compatibility API requires `x-api-key` and
/// `anthropic-version`; other compatible providers use Bearer authentication.
pub fn apply_openai_compatible_catalog_auth(
    request: reqwest::RequestBuilder,
    api_base: &str,
    api_key: &str,
) -> reqwest::RequestBuilder {
    if api_base_is_anthropic(api_base) {
        return request
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION_HEADER_VALUE);
    }

    request.bearer_auth(api_key)
}

fn apply_openai_compatible_profile_env_impl(
    profile: Option<OpenAiCompatibleProfile>,
    respect_named_profile_lock: bool,
) {
    if respect_named_profile_lock && jcode_env::var_os("JCODE_PROVIDER_PROFILE_ACTIVE").is_some() {
        return;
    }

    let vars = [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_AUTH_HEADER_NAME",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_PROVIDER",
        "JCODE_OPENROUTER_NO_FALLBACK",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
    ];

    for var in vars {
        crate::env::remove_var(var);
    }

    if let Some(profile) = profile {
        let resolved = resolve_openai_compatible_profile(profile);
        crate::env::set_var("JCODE_OPENROUTER_API_BASE", &resolved.api_base);
        crate::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", &resolved.api_key_env);
        crate::env::set_var("JCODE_OPENROUTER_ENV_FILE", &resolved.env_file);
        crate::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", &resolved.id);
        crate::env::set_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
        let static_models = openai_compatible_profile_static_models(profile);
        if static_models.is_empty() {
            crate::env::remove_var("JCODE_OPENROUTER_STATIC_MODELS");
        } else {
            crate::env::set_var("JCODE_OPENROUTER_STATIC_MODELS", static_models.join("\n"));
        }
        if resolved.requires_api_key {
            crate::env::remove_var("JCODE_OPENROUTER_ALLOW_NO_AUTH");
            crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-api-key");
        } else {
            crate::env::set_var("JCODE_OPENROUTER_ALLOW_NO_AUTH", "1");
            crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-no-auth");
        }
    }
}

fn inline_key_env_name(profile_name: &str) -> String {
    let suffix = profile_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!("JCODE_PROVIDER_{}_API_KEY", suffix)
}

pub fn clear_anthropic_profile_env() {
    for key in [
        "JCODE_ANTHROPIC_API_BASE",
        "JCODE_ANTHROPIC_API_KEY_NAME",
        "JCODE_ANTHROPIC_ENV_FILE",
        "JCODE_ANTHROPIC_AUTH",
        "JCODE_ANTHROPIC_AUTH_HEADER",
        "JCODE_ANTHROPIC_HEADERS",
        "JCODE_ANTHROPIC_MODEL",
    ] {
        crate::env::remove_var(key);
    }
}

pub fn apply_named_provider_profile_env(profile_name: &str) -> anyhow::Result<String> {
    let config = crate::config::Config::load_strict()?;
    apply_named_provider_profile_env_from_config(profile_name, &config)
}

pub fn apply_named_provider_profile_env_from_config(
    profile_name: &str,
    config: &crate::config::Config,
) -> anyhow::Result<String> {
    let Some(profile) = config.providers.get(profile_name) else {
        anyhow::bail!(
            "Unknown provider profile '{}'. Add [providers.{}] to config.toml.",
            profile_name,
            profile_name
        );
    };

    let api_base = normalize_api_base(&profile.base_url).ok_or_else(|| {
        anyhow::anyhow!(
            "Provider profile '{}' has invalid base_url '{}'. Use https://..., or http:// with a localhost/.local name or a bare IP address.",
            profile_name,
            profile.base_url
        )
    })?;

    if matches!(
        profile.provider_type,
        crate::config::NamedProviderType::AnthropicCompatible
    ) {
        crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", profile_name);
        crate::env::set_var("JCODE_ANTHROPIC_API_BASE", &api_base);
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", "anthropic-api");
        if let Some(model) = profile
            .default_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            crate::env::set_var("JCODE_ANTHROPIC_MODEL", model);
        }

        let key_env = profile
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                profile
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(|key| {
                        let env_name = inline_key_env_name(profile_name);
                        crate::env::set_var(&env_name, key);
                        crate::logging::warn(&format!(
                            "Provider profile '{}' stores an inline API key in config.toml. Prefer api_key_env to avoid accidental leaks.",
                            profile_name
                        ));
                        env_name
                    })
            });
        if let Some(key_env) = key_env {
            if !is_safe_env_key_name(&key_env) {
                anyhow::bail!(
                    "Provider profile '{}' has invalid api_key_env '{}'.",
                    profile_name,
                    key_env
                );
            }
            crate::env::set_var("JCODE_ANTHROPIC_API_KEY_NAME", key_env);
        } else {
            crate::env::remove_var("JCODE_ANTHROPIC_API_KEY_NAME");
        }
        if let Some(env_file) = profile
            .env_file
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !is_safe_env_file_name(env_file) {
                anyhow::bail!(
                    "Provider profile '{}' has invalid env_file '{}'.",
                    profile_name,
                    env_file
                );
            }
            crate::env::set_var("JCODE_ANTHROPIC_ENV_FILE", env_file);
        } else {
            crate::env::remove_var("JCODE_ANTHROPIC_ENV_FILE");
        }

        match profile.auth {
            crate::config::NamedProviderAuth::Bearer => {
                crate::env::set_var("JCODE_ANTHROPIC_AUTH", "bearer");
                crate::env::remove_var("JCODE_ANTHROPIC_AUTH_HEADER");
            }
            crate::config::NamedProviderAuth::Header => {
                crate::env::set_var("JCODE_ANTHROPIC_AUTH", "header");
                crate::env::set_var(
                    "JCODE_ANTHROPIC_AUTH_HEADER",
                    profile.auth_header.as_deref().unwrap_or("x-api-key"),
                );
            }
            crate::config::NamedProviderAuth::None => {
                crate::env::set_var("JCODE_ANTHROPIC_AUTH", "none");
                crate::env::remove_var("JCODE_ANTHROPIC_AUTH_HEADER");
            }
        }
        if profile.headers.is_empty() {
            crate::env::remove_var("JCODE_ANTHROPIC_HEADERS");
        } else {
            crate::env::set_var(
                "JCODE_ANTHROPIC_HEADERS",
                serde_json::to_string(&profile.headers).map_err(|err| {
                    anyhow::anyhow!("failed to serialize Anthropic-compatible headers: {err}")
                })?,
            );
        }
        return Ok(profile_name.to_string());
    }

    clear_anthropic_profile_env();

    crate::env::remove_var("JCODE_PROVIDER_PROFILE_ACTIVE");
    crate::env::remove_var("JCODE_PROVIDER_PROFILE_NAME");
    crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE");
    apply_openai_compatible_profile_env(None);
    crate::env::set_var("JCODE_OPENROUTER_API_BASE", &api_base);
    crate::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", profile_name);
    crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", profile_name);
    let provider_is_openrouter = matches!(
        profile.provider_type,
        crate::config::NamedProviderType::OpenRouter
    );

    let provider_features =
        provider_is_openrouter || profile.provider_routing || profile.allow_provider_pinning;
    crate::env::set_var(
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        if provider_features { "1" } else { "0" },
    );
    crate::env::set_var(
        "JCODE_OPENROUTER_MODEL_CATALOG",
        if profile.model_catalog
            || matches!(
                profile.provider_type,
                crate::config::NamedProviderType::OpenRouter
            )
        {
            "1"
        } else {
            "0"
        },
    );

    if let Some(model) = profile
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        crate::env::set_var("JCODE_OPENROUTER_MODEL", model);
    }

    let static_models = profile
        .models
        .iter()
        .filter(|model| crate::provider::named_provider_model_supports_chat(model))
        .map(|model| model.id.trim())
        .filter(|id| !id.is_empty())
        .collect::<Vec<_>>();
    if !static_models.is_empty() {
        crate::env::set_var("JCODE_OPENROUTER_STATIC_MODELS", static_models.join("\n"));
    }

    match profile.auth {
        crate::config::NamedProviderAuth::None => {
            crate::env::set_var("JCODE_OPENROUTER_ALLOW_NO_AUTH", "1");
            crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-no-auth");
        }
        crate::config::NamedProviderAuth::Bearer | crate::config::NamedProviderAuth::Header => {
            let key_env = profile
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    profile.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(|key| {
                        let env_name = inline_key_env_name(profile_name);
                        crate::env::set_var(&env_name, key);
                        crate::logging::warn(&format!(
                            "Provider profile '{}' stores an inline API key in config.toml. Prefer api_key_env to avoid accidental leaks.",
                            profile_name
                        ));
                        env_name
                    })
                });

            if let Some(key_env) = key_env {
                if !is_safe_env_key_name(&key_env) {
                    anyhow::bail!(
                        "Provider profile '{}' has invalid api_key_env '{}'.",
                        profile_name,
                        key_env
                    );
                }
                crate::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", &key_env);
            }

            if let Some(env_file) = profile
                .env_file
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                if !is_safe_env_file_name(env_file) {
                    anyhow::bail!(
                        "Provider profile '{}' has invalid env_file '{}'.",
                        profile_name,
                        env_file
                    );
                }
                crate::env::set_var("JCODE_OPENROUTER_ENV_FILE", env_file);
            }

            let requires_key = profile
                .requires_api_key
                .unwrap_or(!api_base_uses_localhost(&api_base));
            if !requires_key {
                crate::env::set_var("JCODE_OPENROUTER_ALLOW_NO_AUTH", "1");
                crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-no-auth");
            } else if provider_is_openrouter {
                crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "openrouter-api-key");
            } else {
                crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-api-key");
            }

            match profile.auth {
                crate::config::NamedProviderAuth::Bearer => {
                    crate::env::set_var("JCODE_OPENROUTER_AUTH_HEADER", "bearer");
                }
                crate::config::NamedProviderAuth::Header => {
                    crate::env::set_var("JCODE_OPENROUTER_AUTH_HEADER", "api-key");
                    if let Some(header) = profile
                        .auth_header
                        .as_deref()
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        crate::env::set_var("JCODE_OPENROUTER_AUTH_HEADER_NAME", header);
                    }
                }
                crate::config::NamedProviderAuth::None => {}
            }
        }
    }

    Ok(profile_name.to_string())
}
