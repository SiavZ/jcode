// Purpose: Ask before an API key found in another tool is used and check the keys of an explicit provider choice.
// Invariants: A key source needs a recorded trust decision before it is read. A non-interactive run never prompts.
// Outbound module/file tree:
// src/cli/provider_init/api_key_consent.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use anyhow::Result;

use crate::auth;
use crate::external_auth::{
    can_prompt_for_external_auth, external_auth_blocked_message, prompt_to_trust_external_auth,
};
use crate::provider;
use crate::provider_catalog::resolve_openai_compatible_profile;

fn provider_label_for_api_key_env(env_key: &str) -> String {
    if env_key == "OPENROUTER_API_KEY" {
        return "OpenRouter".to_string();
    }

    crate::provider_catalog::openai_compatible_profiles()
        .iter()
        .find_map(|profile| {
            let resolved = resolve_openai_compatible_profile(*profile);
            (resolved.api_key_env == env_key).then_some(resolved.display_name)
        })
        .unwrap_or_else(|| env_key.to_string())
}

fn provider_login_hint_for_api_key_env(env_key: &str) -> String {
    if env_key == "OPENROUTER_API_KEY" {
        return "jcode login --provider openrouter".to_string();
    }

    crate::provider_catalog::openai_compatible_profiles()
        .iter()
        .find_map(|profile| {
            let resolved = resolve_openai_compatible_profile(*profile);
            (resolved.api_key_env == env_key)
                .then(|| format!("jcode login --provider {}", resolved.id))
        })
        .unwrap_or_else(|| "jcode login".to_string())
}

pub(in crate::cli) fn ensure_external_api_key_auth_allowed_for_explicit_choice(
    env_key: &str,
) -> Result<()> {
    if direct_api_key_configured_for_env(env_key) {
        return Ok(());
    }
    let Some(source) = auth::external::preferred_unconsented_api_key_source_for_env(env_key) else {
        return Ok(());
    };
    let path = source.path()?;
    let provider_name = provider_label_for_api_key_env(env_key);
    let login_hint = provider_login_hint_for_api_key_env(env_key);
    if !can_prompt_for_external_auth() {
        anyhow::bail!(external_auth_blocked_message(
            &provider_name,
            source.display_name(),
            &path,
            &login_hint,
        ));
    }
    if prompt_to_trust_external_auth(&provider_name, source.display_name(), &path)? {
        auth::external::trust_external_auth_source(source)?;
        return Ok(());
    }
    anyhow::bail!(
        "Skipped trusting external {} credentials. Run `{}` to authenticate jcode directly.",
        provider_name,
        login_hint
    )
}

pub(super) fn ensure_anthropic_api_auth_allowed_for_explicit_choice() -> Result<()> {
    if jcode_env::var_os("JCODE_NAMED_PROVIDER_PROFILE").is_some() {
        if jcode_env::var("JCODE_ANTHROPIC_AUTH")
            .is_ok_and(|mode| mode.trim().eq_ignore_ascii_case("none"))
        {
            return Ok(());
        }
        let key = jcode_env::var("JCODE_ANTHROPIC_API_KEY_NAME")
            .ok()
            .filter(|key| !key.trim().is_empty())
            .unwrap_or_else(|| "ANTHROPIC_API_KEY".to_string());
        if jcode_env::var("JCODE_ANTHROPIC_ENV_FILE")
            .is_ok_and(|file| direct_env_file_contains_key(&key, &file))
        {
            return Ok(());
        }
        return ensure_external_api_key_auth_allowed_for_explicit_choice(&key);
    }
    ensure_external_api_key_auth_allowed_for_explicit_choice("ANTHROPIC_API_KEY")
}

fn direct_api_key_configured_for_env(env_key: &str) -> bool {
    let env_key = env_key.trim();
    if env_key.is_empty() {
        return false;
    }
    if jcode_env::var(env_key)
        .ok()
        .map(|key| !key.trim().is_empty())
        .unwrap_or(false)
    {
        return true;
    }

    crate::provider_catalog::openai_compatible_profiles()
        .iter()
        .filter_map(|profile| {
            let resolved = resolve_openai_compatible_profile(*profile);
            (resolved.api_key_env == env_key).then_some(resolved.env_file)
        })
        .any(|env_file| direct_env_file_contains_key(env_key, &env_file))
}

fn direct_env_file_contains_key(env_key: &str, env_file: &str) -> bool {
    if !crate::provider_catalog::is_safe_env_file_name(env_file) {
        return false;
    }
    let Some(config_dir) = crate::storage::app_config_dir().ok() else {
        return false;
    };
    let path = config_dir.join(env_file);
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    let prefix = format!("{}=", env_key);
    content.lines().any(|line| {
        line.strip_prefix(&prefix)
            .map(|key| !key.trim().trim_matches('"').trim_matches('\'').is_empty())
            .unwrap_or(false)
    })
}

pub(super) fn maybe_enable_external_api_key_auth_for_auto(
    has_other_provider: bool,
) -> Result<bool> {
    if provider::openrouter::has_credentials() {
        return Ok(true);
    }
    if has_other_provider {
        return Ok(false);
    }

    // One file can hold keys for several providers; a "no" covers the file.
    let mut declined = Vec::new();
    for (env_key, _) in crate::provider_catalog::openrouter_like_api_key_sources() {
        for source in auth::external::unconsented_api_key_sources_for_env(&env_key) {
            if declined.contains(&source) {
                continue;
            }
            let path = source.path()?;
            let provider_name = provider_label_for_api_key_env(&env_key);
            let login_hint = provider_login_hint_for_api_key_env(&env_key);
            if !can_prompt_for_external_auth() {
                crate::logging::warn(&external_auth_blocked_message(
                    &provider_name,
                    source.display_name(),
                    &path,
                    &login_hint,
                ));
                return Ok(false);
            }
            if prompt_to_trust_external_auth(&provider_name, source.display_name(), &path)? {
                auth::external::trust_external_auth_source(source)?;
                return Ok(provider::openrouter::has_credentials());
            }
            declined.push(source);
        }
    }

    Ok(false)
}
