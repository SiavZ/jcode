// Purpose: Resolve compatible endpoints, profile selections and cached defaults for provider setup.
// Invariants: Key ranked defaults by catalog content and endpoint and isolate regional key overrides.
// Outbound module/file tree:
// crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/key_sources.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/provider_catalog/static_models.rs
// ├── crates/jcode-base/src/provider_catalog_muse_tests.rs
// ├── crates/jcode-base/src/provider_catalog_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_catalog.rs
// ├── ./crates/jcode-app-core/src/{mobile_push.rs, serverless_client_helpers_01.rs}
// ├── ./crates/jcode-app-core/src/server/{history_provider_label.rs, jade_relay.rs, runtime_special_commands.rs}
// ├── ./crates/jcode-app-core/src/server/{spawn_policy.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{settings.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{credential_lifecycle.rs} ./crates/jcode-base/src/auth/{account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{api_key_login.rs, azure.rs, doctor.rs, integration.rs, lifecycle.rs}
// ├── ./crates/jcode-base/src/auth/{lifecycle_activation.rs, provider_keys_1_tests.rs, status_assessment.rs, status_detail.rs}
// ├── ./crates/jcode-base/src/auth/{status_lookup.rs, status_probes.rs, test_sandbox.rs}
// ├── ./crates/jcode-base/src/auth/account_pool/{routes.rs} ./crates/jcode-base/src/auth/lifecycle/{selection.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs, mod.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/ranking/{providers.rs}
// ├── ./crates/jcode-base/src/auth/tests/{login_sources.rs, provider_status.rs} ./crates/jcode-base/src/{embedding_backend.rs}
// ├── ./crates/jcode-base/src/{lib.rs, provider_catalog_tests.rs, provider_catalog_tests_additional_tests.rs}
// ├── ./crates/jcode-base/src/external_auth/{validation.rs} ./crates/jcode-base/src/jev/{laya.rs, route_resolution.rs}
// ├── ./crates/jcode-base/src/live_tests/{roster.rs} ./crates/jcode-base/src/model_pricing/{lookup.rs}
// ├── ./crates/jcode-base/src/provider/{anthropic.rs, auth_change.rs, catalog_memo.rs, catalog_remote_routes.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_scheduler.rs, config_default.rs, direct_profile_routes.rs, external.rs}
// ├── ./crates/jcode-base/src/provider/{openrouter.rs, profile_switch.rs, runtime_switch.rs, selection.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{native.rs, openrouter.rs}
// ├── ./crates/jcode-base/src/provider/models/{availability.rs, catalog_scope.rs, catalog_scope_tests.rs}
// ├── ./crates/jcode-base/src/provider/multi_provider/{pool.rs} ./crates/jcode-base/src/provider/pricing/{auth_memo.rs}
// ├── ./crates/jcode-base/src/provider/selection/{session.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{auth_refresh.rs, catalog_discovery.rs, compatible_identity.rs, environment.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution.rs, profile_catalog.rs, profile_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{route_transitions.rs} ./crates/jcode-base/src/provider_activity/{source_keys.rs}
// ├── ./crates/jcode-base/src/provider_catalog/{model_ranking.rs, profile_credentials.rs, profile_env.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{models.rs} ./crates/jcode-base/src/usage/{tasks.rs}
// ├── ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs, provider_e2e.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/{tests.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{cerebras.rs, live_cerebras.rs, live_opencode.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{live_target.rs, matrix.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{compatible.rs, tests.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{wiring.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{catalog_cache.rs, catalog_fetch.rs, lib.rs, model_capabilities.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{muse_native_tests.rs, openai_compatible_runtime.rs, openrouter_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{profile_config.rs, profile_refresh.rs, request_options.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs, runtime_identity.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{context_limits.rs, profile_detection.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{profile_options.rs}
// ├── ./crates/jcode-tui/src/tui/{account_picker.rs, inline_picker.rs, login_picker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth.rs, auth_account_commands.rs, auth_account_picker.rs, auth_tests.rs, auth_types.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_accounts.rs, onboarding_flow.rs, onboarding_serverless_part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{support.rs, tui_state_identity.rs} ./crates/jcode-tui/src/tui/app/auth/{auth_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_muse.rs, azure.rs, completion.rs, key_detection.rs, key_prompts.rs, logout.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{profile_input.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{diagnostics.rs, settings.rs, targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, credentials.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/{management.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/command/{reply.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{onboarding.rs, picker.rs, start.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/tests/{imports.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{helpers.rs, model_choice.rs, openers.rs, preview.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{provider_scopes.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{auth_mapping.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{usage_details.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{provider_env.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{login_and_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/{model_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{cerebras_login.rs, login_preview.rs}
// ├── ./crates/jcode-tui/src/tui/login_picker/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_inventory/{loading.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{provider_label.rs} ./src/bin/memory_recall_bench/{embedding_backends.rs}
// ├── ./src/cli/auth_test/{choice.rs, context_audit.rs, post_login.rs, run.rs} ./src/cli/commands/{provider_setup.rs}
// ├── ./src/cli/commands/report_info/{auth_status.rs, providers.rs, tests.rs} ./src/cli/commands/tests/{auth_test_planning.rs}
// ├── ./src/cli/{dispatch.rs, login.rs, provider_init.rs, startup.rs} ./src/cli/dispatch/{server_lifecycle.rs}
// ├── ./src/cli/login/{after_login.rs, azure.rs, openai_compatible.rs, scriptable.rs, tests.rs}
// ├── ./src/cli/login/google/{transactional_tests.rs} ./src/cli/login/scriptable/{start.rs}
// ├── ./src/cli/login/tests/{claude_identity.rs, pending_login.rs} ./src/cli/provider_init/{api_key_consent.rs}
// ├── ./src/cli/provider_init/{auto_detection.rs, login_bootstrap.rs, login_mapping.rs}
// ├── ./src/cli/provider_init/tests/{choice_mapping.rs, explicit_credentials.rs, external_auth_consent.rs, login_menu.rs}
// └── ./src/cli/provider_init/tests/{profile_env.rs}
pub use jcode_provider_env::{
    load_api_key_from_env_or_config, load_env_value_from_config_file,
    load_env_value_from_env_or_config, register_api_key_fallback_resolver,
    save_env_value_to_env_file, save_named_api_key,
};
pub use jcode_provider_metadata::*;
use std::collections::{HashMap, HashSet};

pub const OPENAI_COMPAT_LOCAL_ENABLED_ENV: &str = "JCODE_OPENAI_COMPAT_LOCAL_ENABLED";
pub const MINIMAX_CHINA_API_BASE: &str = "https://api.minimaxi.com/v1";
pub const MINIMAX_CHINA_SETUP_URL: &str = "https://platform.minimaxi.com/docs/llms.txt";

mod profile_credentials;
pub use profile_credentials::{
    ProfileLogin, load_openai_compatible_profile_api_key, load_runtime_api_key,
    openai_compatible_profile_is_configured,
};

pub fn api_base_uses_localhost(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };

    let Some(host) = parsed.host_str().map(|host| host.to_ascii_lowercase()) else {
        return false;
    };

    if host == "localhost" || host.ends_with(".local") {
        return true;
    }

    // A bare IP names one machine, like loopback: a self-hosted inference
    // server reached by address needs no key by default, whether that address
    // is private or public.
    ip_addr_from_host(&host).is_some()
}

/// Resolve a profile's endpoint and credential bindings (api base, key env,
/// env file, `requires_api_key`) without picking a default model.
///
/// Choosing the default model reads the profile's cached model catalog from
/// disk and ranks it, which costs milliseconds per profile. Credential checks
/// (auth status, which runs on the TUI's first frame across every profile)
/// never look at the model, so they use this cheaper path.
fn resolve_openai_compatible_profile_endpoint(
    profile: OpenAiCompatibleProfile,
    api_key_hint: Option<&str>,
) -> ResolvedOpenAiCompatibleProfile {
    let mut resolved = ResolvedOpenAiCompatibleProfile {
        id: profile.id.to_string(),
        display_name: profile.display_name.to_string(),
        api_base: profile.api_base.to_string(),
        api_key_env: profile.api_key_env.to_string(),
        env_file: profile.env_file.to_string(),
        setup_url: profile.setup_url.to_string(),
        default_model: profile.default_model.map(ToString::to_string),
        requires_api_key: profile.requires_api_key,
    };

    // MiniMax historically used OPENAI_API_KEY because it exposes an
    // OpenAI-compatible API. Prefer the dedicated key, but keep existing
    // installations working when only the legacy binding is configured.
    if profile.id == MINIMAX_PROFILE.id
        && load_env_value_from_env_or_config(profile.api_key_env, profile.env_file).is_none()
        && load_env_value_from_env_or_config("OPENAI_API_KEY", profile.env_file).is_some()
    {
        resolved.api_key_env = "OPENAI_API_KEY".to_string();
    }

    apply_profile_key_based_endpoint_overrides(profile, &mut resolved, api_key_hint);

    if profile.id != OPENAI_COMPAT_PROFILE.id {
        return resolved;
    }

    if let Some(base) = env_override("JCODE_OPENAI_COMPAT_API_BASE") {
        if let Some(normalized) = normalize_api_base(&base) {
            resolved.api_base = normalized;
        } else {
            eprintln!(
                "Warning: ignoring invalid JCODE_OPENAI_COMPAT_API_BASE '{}'. Use https://..., or http:// with a localhost/.local name or a bare IP address.",
                base
            );
        }
    }

    if let Some(key_name) = env_override("JCODE_OPENAI_COMPAT_API_KEY_NAME") {
        if is_safe_env_key_name(&key_name) {
            resolved.api_key_env = key_name;
        } else {
            eprintln!(
                "Warning: ignoring invalid JCODE_OPENAI_COMPAT_API_KEY_NAME '{}'.",
                key_name
            );
        }
    }

    if let Some(env_file) = env_override("JCODE_OPENAI_COMPAT_ENV_FILE") {
        if is_safe_env_file_name(&env_file) {
            resolved.env_file = env_file;
        } else {
            eprintln!(
                "Warning: ignoring invalid JCODE_OPENAI_COMPAT_ENV_FILE '{}'.",
                env_file
            );
        }
    }

    if let Some(setup_url) = env_override("JCODE_OPENAI_COMPAT_SETUP_URL") {
        resolved.setup_url = setup_url;
    }

    if let Some(model) = env_override("JCODE_OPENAI_COMPAT_DEFAULT_MODEL") {
        resolved.default_model = Some(model);
    }

    if api_base_uses_localhost(&resolved.api_base) {
        resolved.requires_api_key = false;
    }

    resolved
}

#[path = "provider_catalog/model_ranking.rs"]
mod model_ranking;
#[cfg(test)]
use model_ranking::openai_compatible_model_quality_tier;

pub use model_ranking::{
    newest_released_model_for_openai_compatible_profile, resolve_openai_compatible_profile,
    resolve_openai_compatible_profile_with_api_key_hint,
};

fn apply_profile_key_based_endpoint_overrides(
    profile: OpenAiCompatibleProfile,
    resolved: &mut ResolvedOpenAiCompatibleProfile,
    api_key_hint: Option<&str>,
) {
    if profile.id != MINIMAX_PROFILE.id {
        return;
    }

    let key = api_key_hint
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(ToString::to_string)
        .or_else(|| load_env_value_from_env_or_config(&resolved.api_key_env, &resolved.env_file));

    if key
        .as_deref()
        .map(|key| key.trim_start().starts_with("sk-cp-"))
        .unwrap_or(false)
    {
        resolved.api_base = MINIMAX_CHINA_API_BASE.to_string();
        resolved.setup_url = MINIMAX_CHINA_SETUP_URL.to_string();
    }
}

pub fn resolve_openai_compatible_profile_selection(input: &str) -> Option<OpenAiCompatibleProfile> {
    let provider = resolve_login_provider(input)?;
    match provider.target {
        LoginProviderTarget::OpenAiCompatible(profile) => Some(profile),
        _ => None,
    }
}

pub fn active_openai_compatible_display_name() -> Option<String> {
    if let Ok(profile_name) = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE") {
        let trimmed = profile_name.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    if let Ok(namespace) = jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE") {
        let trimmed = namespace.trim();
        if let Some(profile) = openai_compatible_profiles()
            .iter()
            .copied()
            .find(|profile| profile.id == trimmed)
        {
            return Some(profile.display_name.to_string());
        }
    }

    let api_base = jcode_env::var("JCODE_OPENROUTER_API_BASE")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| env_override("JCODE_OPENAI_COMPAT_API_BASE"));

    let api_base = api_base.and_then(|value| normalize_api_base(&value))?;

    for profile in openai_compatible_profiles().iter().copied() {
        if normalize_api_base(profile.api_base).as_deref() == Some(api_base.as_str()) {
            return Some(profile.display_name.to_string());
        }
    }

    if !api_base.contains("openrouter.ai") {
        return Some("OpenAI-compatible".to_string());
    }

    None
}

pub fn runtime_provider_display_name(provider_name: &str) -> String {
    if provider_name.eq_ignore_ascii_case("openrouter") {
        if let Ok(runtime_provider) = jcode_env::var("JCODE_RUNTIME_PROVIDER")
            && runtime_provider.trim().eq_ignore_ascii_case("azure-openai")
        {
            return "Azure OpenAI".to_string();
        }

        active_openai_compatible_display_name().unwrap_or_else(|| "OpenRouter".to_string())
    } else {
        provider_name.to_string()
    }
}

pub fn openai_compatible_profile_by_id(id: &str) -> Option<OpenAiCompatibleProfile> {
    let normalized = id.trim().to_ascii_lowercase();
    openai_compatible_profiles()
        .iter()
        .copied()
        .find(|profile| profile.id == normalized)
}

pub fn openai_compatible_profile_id_for_api_base(api_base: &str) -> Option<&'static str> {
    let normalized = normalize_api_base(api_base)?;
    openai_compatible_profiles()
        .iter()
        .copied()
        .find(|profile| {
            normalize_api_base(profile.api_base).as_deref() == Some(normalized.as_str())
        })
        .map(|profile| profile.id)
}

pub fn openai_compatible_profile_id_for_display_name(display_name: &str) -> Option<&'static str> {
    let normalized = display_name.trim().to_ascii_lowercase();
    openai_compatible_profiles()
        .iter()
        .copied()
        .find(|profile| {
            profile.id == normalized
                || profile
                    .display_name
                    .eq_ignore_ascii_case(display_name.trim())
        })
        .map(|profile| profile.id)
}

mod static_models;
pub use static_models::{
    openai_compatible_profile_context_limit, openai_compatible_profile_model_supports_chat,
    openai_compatible_profile_static_context_limits, openai_compatible_profile_static_models,
};
mod profile_env;
pub use profile_env::{
    ANTHROPIC_VERSION_HEADER_VALUE, api_base_is_anthropic, apply_named_provider_profile_env,
    apply_named_provider_profile_env_from_config, apply_openai_compatible_catalog_auth,
    apply_openai_compatible_profile_env, clear_anthropic_profile_env,
    force_apply_openai_compatible_profile_env,
};
mod key_sources;
pub use key_sources::{
    active_named_provider_profile_credential_source, configured_api_key_source,
    openrouter_like_api_key_sources,
};
use key_sources::{
    active_named_provider_profile_is_configured, env_override, nonempty_env, parse_bool_like,
};

/// A deliberate choice can be saved before a worker runtime exists. Pin
/// the configured destination at selection time and verify it on attach.
pub fn configured_gateway_binding(profile: &crate::config::NamedProviderConfig) -> Option<String> {
    let mut endpoint = normalize_api_base(&profile.base_url)?;
    if profile.provider_type == crate::config::NamedProviderType::AnthropicCompatible {
        if !endpoint.ends_with("/messages") {
            endpoint.push_str("/messages");
        }
        gateway_binding("anthropic-compatible", &endpoint)
    } else {
        gateway_binding("openai-compatible", &endpoint)
    }
}

/// Compare actual request destinations without retaining a URL or any key.
/// Reject ambiguous bases instead of ignoring potentially significant fields.
pub fn gateway_binding(protocol: &str, endpoint: &str) -> Option<String> {
    let url = match url::Url::parse(endpoint) {
        Ok(url) => url,
        Err(error) => {
            // The URL may contain a credential. ParseError only describes the failure.
            crate::logging::warn(&format!("Cannot identify gateway endpoint ({error})"));
            return None;
        }
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(crate::artifacts::digest(
        format!("{protocol}\0{url}").as_bytes(),
    ))
}

#[cfg(test)]
#[path = "provider_catalog_tests.rs"]
mod provider_catalog_tests;

#[cfg(test)]
#[path = "provider_catalog_muse_tests.rs"]
mod provider_catalog_muse_tests;
