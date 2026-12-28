// Purpose: Resolve configured compatible keys, the current key of a named profile and native Muse subscription credentials.
// Invariants: Require opt-in and the official profile identity before reading the native Muse credential, and give a runtime only a key saved for its own address.
// Outbound module/file tree:
// crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/key_sources.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog_muse_tests.rs
// ├── crates/jcode-base/src/provider_catalog_tests.rs
// └── crates/jcode-base/src/provider_catalog_tests/credentials.rs
use super::*;
use crate::config::{NamedProviderAuth, NamedProviderConfig, NamedProviderType};
use std::sync::{Arc, Mutex};

/// The login of one `[providers.<name>]` profile, for a runtime that stays open.
///
/// It follows a renewed key. A runtime keeps the address it was opened with, so
/// once the profile has another address, its key is not for this runtime. The
/// last key from before is then used.
#[derive(Clone)]
pub struct ProfileLogin {
    name: String,
    api_base: String,
    ad_hoc: Option<Box<NamedProviderConfig>>,
    last: Arc<Mutex<Option<String>>>,
}

impl ProfileLogin {
    /// `None` if the profile has no key of its own or is not at `api_base`.
    pub fn new(name: &str, profile: &NamedProviderConfig, api_base: &str) -> Option<Self> {
        let names_key = [&profile.api_key_env, &profile.api_key]
            .into_iter()
            .any(|value| nonempty(value).is_some());
        let usable = names_key
            && profile.auth != NamedProviderAuth::None
            && normalize_api_base(&profile.base_url).as_deref() == Some(api_base);
        usable.then(|| Self {
            name: name.to_string(),
            api_base: api_base.to_string(),
            // Standalone constructors have no configured identity to follow.
            ad_hoc: (crate::config::config().providers.get(name) != Some(profile))
                .then(|| Box::new(profile.clone())),
            last: Arc::new(Mutex::new(named_profile_key(profile))),
        })
    }

    /// The key to send now. `None` if the profile no longer has one.
    pub fn key(&self) -> Option<String> {
        if let Some(profile) = &self.ad_hoc {
            return named_profile_key(profile);
        }
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A missing profile may have been renamed. Its env file can already
        // belong to a different endpoint, and the initial inline key is stale.
        if let Some(profile) = crate::config::config().providers.get(&self.name)
            && normalize_api_base(&profile.base_url).as_deref() == Some(self.api_base.as_str())
        {
            *last = named_profile_key(profile);
        }
        last.clone()
    }
}

fn nonempty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn named_profile_key(profile: &NamedProviderConfig) -> Option<String> {
    let from_env = nonempty(&profile.api_key_env).and_then(|name| {
        match nonempty(&profile.env_file) {
            None => nonempty_env(name),
            // A Claude gateway does not get a key from the login of another tool.
            Some(file) if profile.provider_type == NamedProviderType::AnthropicCompatible => {
                load_env_value_from_env_or_config(name, file)
            }
            Some(file) => load_api_key_from_env_or_config(name, file),
        }
    });
    from_env.or_else(|| nonempty(&profile.api_key).map(str::to_string))
}

/// Resolve built-in profile credentials without mixing Muse subscription login
/// with user-created, pay-as-you-go Meta keys. Named profiles continue to use
/// the ordinary env/config resolver and never receive this stored credential.
pub fn load_openai_compatible_profile_api_key(
    profile: &ResolvedOpenAiCompatibleProfile,
) -> Option<String> {
    if profile.id == "muse-subscription" {
        if profile.api_base != "https://api.meta.ai/v1"
            || profile.api_key_env != "JCODE_MUSE_SUBSCRIPTION_API_KEY"
            || profile.env_file != "muse-subscription.env"
        {
            return None;
        }
        crate::auth::muse::ensure_enabled().ok()?;
        return crate::auth::muse::load_credentials()
            .ok()
            .map(|credentials| credentials.api_key);
    }
    load_api_key_from_env_or_config(&profile.api_key_env, &profile.env_file)
}

/// Resolve the shared compatible-transport key from its configured env name and
/// file. The Muse subscription route stores its minted key in a Jcode-managed
/// credential file rather than an env file, so credential presence checks must
/// consult that store too or a signed-in Muse account looks unconfigured.
pub fn load_runtime_api_key(key_name: &str, env_file: &str) -> Option<String> {
    if let Some(key) = load_api_key_from_env_or_config(key_name, env_file) {
        return Some(key);
    }
    if key_name == "JCODE_MUSE_SUBSCRIPTION_API_KEY" && env_file == "muse-subscription.env" {
        crate::auth::muse::ensure_enabled().ok()?;
        return crate::auth::muse::load_credentials()
            .ok()
            .map(|credentials| credentials.api_key);
    }
    None
}

pub fn openai_compatible_profile_is_configured(profile: OpenAiCompatibleProfile) -> bool {
    // A named profile or unrelated Meta API key must not make this native
    // subscription route appear configured.
    if profile.id == "muse-subscription" {
        return load_openai_compatible_profile_api_key(
            &resolve_openai_compatible_profile_endpoint(profile, None),
        )
        .is_some();
    }
    // When a named config profile (`[providers.<name>]`, selected via
    // `--provider-profile`) is active, its credentials live under the runtime
    // env vars set by `apply_named_provider_profile_env`, not the built-in
    // `openai-compatible.env`. Honor those first so auth-test does not report a
    // false `not_configured` for a correctly-configured named profile (#402).
    if profile.id == OPENAI_COMPAT_PROFILE.id
        && let Some(configured) = active_named_provider_profile_is_configured()
    {
        return configured;
    }

    let resolved = resolve_openai_compatible_profile_endpoint(profile, None);
    if load_api_key_from_env_or_config(&resolved.api_key_env, &resolved.env_file).is_some() {
        return true;
    }

    if resolved.requires_api_key {
        return false;
    }

    if profile.id == OPENAI_COMPAT_PROFILE.id && api_base_uses_localhost(&resolved.api_base) {
        return true;
    }

    load_env_value_from_env_or_config(OPENAI_COMPAT_LOCAL_ENABLED_ENV, &resolved.env_file)
        .map(|value| parse_bool_like(&value))
        .unwrap_or(false)
}
