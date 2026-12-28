// Purpose: Collect compatible key sources and resolve named profile configuration.
// Invariants: Validate overrides, respect explicit no-auth settings and deduplicate source pairs.
// Outbound module/file tree:
// crates/jcode-base/src/provider_catalog/key_sources.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_catalog/key_sources.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog_tests/credentials.rs
// └── crates/jcode-base/src/provider_catalog_tests/login.rs
use super::*;

pub fn openrouter_like_api_key_sources() -> Vec<(String, String)> {
    let mut sources = Vec::with_capacity(10);
    sources.push((
        "OPENROUTER_API_KEY".to_string(),
        "openrouter.env".to_string(),
    ));

    for profile in openai_compatible_profiles() {
        if profile.requires_api_key {
            sources.push((
                profile.api_key_env.to_string(),
                profile.env_file.to_string(),
            ));
        }
    }

    if let Some(source) = configured_api_key_source(
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "OPENROUTER_API_KEY",
        "openrouter.env",
    ) {
        sources.push(source);
    }

    if let Some(source) = configured_api_key_source(
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
        OPENAI_COMPAT_PROFILE.api_key_env,
        OPENAI_COMPAT_PROFILE.env_file,
    ) {
        sources.push(source);
    }

    dedup_sources(sources)
}

pub(super) fn parse_bool_like(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Resolve the active named provider profile's credential env var + env file,
/// as set by [`apply_named_provider_profile_env`], if one is active.
///
/// Returns `(api_key_env, env_file)` describing where to look for the key.
pub fn active_named_provider_profile_credential_source() -> Option<(String, String)> {
    // Presence of this var marks an active named profile (set by
    // `apply_named_provider_profile_env`).
    let _profile_name = nonempty_env("JCODE_NAMED_PROVIDER_PROFILE")?;

    let key_env = nonempty_env("JCODE_OPENROUTER_API_KEY_NAME")
        .unwrap_or_else(|| "OPENROUTER_API_KEY".to_string());
    let env_file =
        nonempty_env("JCODE_OPENROUTER_ENV_FILE").unwrap_or_else(|| "openrouter.env".to_string());
    Some((key_env, env_file))
}

/// Whether the active named provider profile has credentials available.
///
/// Returns `None` when no named profile is active (so callers fall back to the
/// built-in profile checks), `Some(true)` when the profile is no-auth or has a
/// key, and `Some(false)` when a key is required but missing.
pub(super) fn active_named_provider_profile_is_configured() -> Option<bool> {
    let (key_env, env_file) = active_named_provider_profile_credential_source()?;

    // A no-auth profile (localhost or explicit allow-no-auth) is configured.
    if jcode_env::var("JCODE_OPENROUTER_ALLOW_NO_AUTH")
        .map(|v| parse_bool_like(&v))
        .unwrap_or(false)
    {
        return Some(true);
    }

    Some(load_api_key_from_env_or_config(&key_env, &env_file).is_some())
}

pub fn configured_api_key_source(
    key_var: &str,
    file_var: &str,
    default_key: &str,
    default_file: &str,
) -> Option<(String, String)> {
    if jcode_env::var_os(key_var).is_none() && jcode_env::var_os(file_var).is_none() {
        return None;
    }

    let env_key = nonempty_env(key_var).unwrap_or_else(|| default_key.to_string());
    let file_name = nonempty_env(file_var).unwrap_or_else(|| default_file.to_string());

    if !is_safe_env_key_name(&env_key) {
        crate::logging::warn(&format!(
            "Ignoring invalid {}='{}' while probing auth status",
            key_var, env_key
        ));
        return None;
    }
    if !is_safe_env_file_name(&file_name) {
        crate::logging::warn(&format!(
            "Ignoring invalid {}='{}' while probing auth status",
            file_var, file_name
        ));
        return None;
    }

    Some((env_key, file_name))
}

pub(super) fn nonempty_env(name: &str) -> Option<String> {
    let Ok(value) = jcode_env::var(name) else {
        return None;
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(super) fn env_override(name: &str) -> Option<String> {
    nonempty_env(name)
        .or_else(|| load_env_value_from_env_or_config(name, OPENAI_COMPAT_PROFILE.env_file))
}

fn dedup_sources(sources: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(sources.len());
    for (env_key, env_file) in sources {
        if seen.insert((env_key.clone(), env_file.clone())) {
            deduped.push((env_key, env_file));
        }
    }
    deduped
}
