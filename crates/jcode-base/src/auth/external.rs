// Purpose: Discover supported external stores, check path-specific trust and select approved API keys and OAuth credentials.
// Invariants: Keep discovery separate from authorization and preserve source identity when checking an existing refresh grant.
// Outbound module/file tree:
// crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/external/formats.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/external/trust.rs
// ├── crates/jcode-base/src/auth/external_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/external/profile_tests.rs
// ├── crates/jcode-base/src/auth/external_tests.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── src/cli/provider_init/api_key_consent.rs
// ├── src/cli/provider_init/oauth_consent.rs
// ├── src/cli/provider_init/tests/external_auth_consent.rs
// └── src/cli/startup.rs
use anyhow::Result;
use serde_json::Value;

mod trust;
pub use trust::trust_external_auth_source;

mod sources;
pub use sources::*;

mod formats;
use formats::*;

const SOURCES: [ExternalAuthSource; 4] = [
    ExternalAuthSource::OpenCode,
    ExternalAuthSource::Pi,
    ExternalAuthSource::OpenClaw,
    ExternalAuthSource::Hermes,
];

pub fn has_any_unconsented_external_auth() -> bool {
    SOURCES
        .into_iter()
        .filter(|source| source.path().map(|path| path.exists()).unwrap_or(false))
        .any(|source| !source_allowed(source) && source_has_supported_auth(source))
}

pub fn unconsented_sources() -> Vec<ExternalAuthSource> {
    detected_sources()
        .into_iter()
        .filter(|source| !source_allowed(*source))
        .collect()
}

/// Every shared auth file on this machine that holds a login jcode can use,
/// whether or not jcode already trusts it.
pub fn detected_sources() -> Vec<ExternalAuthSource> {
    SOURCES
        .into_iter()
        .filter(|source| source.path().map(|path| path.exists()).unwrap_or(false))
        .filter(|source| source_has_supported_auth(*source))
        .collect()
}

pub fn source_provider_labels(source: ExternalAuthSource) -> Vec<&'static str> {
    let mut labels = Vec::new();
    if source_contains_oauth_provider(source, OPENAI_OAUTH_KEYS).unwrap_or(false) {
        labels.push("OpenAI/Codex");
    }
    if source_contains_oauth_provider(source, &["anthropic", "claude"]).unwrap_or(false) {
        labels.push("Claude");
    }
    if source_contains_oauth_provider(source, &["google-gemini-cli", "gemini-cli", "gemini"])
        .unwrap_or(false)
    {
        labels.push("Gemini");
    }
    // Antigravity authentication belongs exclusively to the official agy CLI.
    // Existing imported tokens are left untouched but are not offered as logins.
    if source_contains_oauth_provider(source, &["github-copilot", "copilot"]).unwrap_or(false) {
        labels.push("GitHub Copilot");
    }
    if source_contains_supported_api_key(source).unwrap_or(false) {
        labels.push("OpenRouter/API-key providers");
    }
    labels
}

pub fn preferred_unconsented_api_key_source() -> Option<ExternalAuthSource> {
    SOURCES
        .into_iter()
        .filter(|source| source.path().map(|path| path.exists()).unwrap_or(false))
        .find(|source| {
            !source_allowed(*source) && source_contains_supported_api_key(*source).unwrap_or(false)
        })
}

pub fn preferred_unconsented_api_key_source_for_env(env_key: &str) -> Option<ExternalAuthSource> {
    unconsented_api_key_sources_for_env(env_key).next()
}

/// Every untrusted source that holds a key for `env_key`, preferred first.
pub fn unconsented_api_key_sources_for_env(
    env_key: &str,
) -> impl Iterator<Item = ExternalAuthSource> {
    SOURCES
        .into_iter()
        .filter(|source| source.path().map(|path| path.exists()).unwrap_or(false))
        .filter(move |source| {
            !source_allowed(*source)
                && load_api_key_from_source(*source, env_key)
                    .map(|key| !key.trim().is_empty())
                    .unwrap_or(false)
        })
}

pub fn preferred_unconsented_openai_oauth_source() -> Option<ExternalAuthSource> {
    preferred_unconsented_oauth_source_for_candidates(OPENAI_OAUTH_KEYS)
}

pub fn preferred_unconsented_anthropic_oauth_source() -> Option<ExternalAuthSource> {
    preferred_unconsented_oauth_source_for_candidates(&["anthropic", "claude"])
}

pub fn preferred_unconsented_gemini_oauth_source() -> Option<ExternalAuthSource> {
    preferred_unconsented_oauth_source_for_candidates(&[
        "google-gemini-cli",
        "gemini-cli",
        "gemini",
    ])
}

pub fn preferred_unconsented_antigravity_oauth_source() -> Option<ExternalAuthSource> {
    preferred_unconsented_oauth_source_for_candidates(&["google-antigravity", "antigravity"])
}

pub fn load_api_key_for_env(env_key: &str) -> Option<String> {
    for source in SOURCES {
        if !source_allowed(source) {
            continue;
        }
        if let Some(key) = load_api_key_from_source(source, env_key) {
            return Some(key);
        }
    }
    None
}

const OPENAI_OAUTH_KEYS: &[&str] = &["openai-codex", "openai_codex", "openai"];

pub fn load_openai_oauth_tokens() -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_for_candidates(OPENAI_OAUTH_KEYS)
}

pub(super) fn openai_oauth_tokens_from(source: ExternalAuthSource) -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_from([source], OPENAI_OAUTH_KEYS)
}

pub fn load_copilot_oauth_token() -> Option<String> {
    load_oauth_tokens_for_candidates(&["github-copilot", "copilot"])
        .map(|tokens| tokens.access_token)
}

pub fn source_has_copilot_oauth(source: ExternalAuthSource) -> bool {
    source_contains_oauth_provider(source, &["github-copilot", "copilot"]).unwrap_or(false)
}

pub fn load_gemini_oauth_tokens() -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_for_candidates(&["google-gemini-cli", "gemini-cli", "gemini"])
}

pub fn load_antigravity_oauth_tokens() -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_for_candidates(&["google-antigravity", "antigravity"])
}

pub fn load_anthropic_oauth_tokens() -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_for_candidates(&["anthropic", "claude"])
}

pub(in crate::auth) fn load_anthropic_oauth_tokens_with_source<T>(
    mut resolve: impl FnMut(ExternalOAuthTokens, ExternalAuthSource) -> Result<(T, i64)>,
) -> Result<Option<T>> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut expired = None;
    for (tokens, source) in oauth_candidates(SOURCES, &["anthropic", "claude"]) {
        // Keep the original source witness while comparing its retained successor.
        let (candidate, expires_at) = resolve(tokens, source)?;
        if expires_at > now_ms {
            return Ok(Some(candidate));
        }
        if expired.is_none() {
            expired = Some(candidate);
        }
    }
    Ok(expired)
}

pub(in crate::auth) fn has_approved_anthropic_refresh_token(refresh_token: &str) -> bool {
    SOURCES.into_iter().any(|source| {
        find_approved_anthropic_oauth_tokens(source, |tokens| tokens.refresh_token == refresh_token)
            .is_some()
    })
}

pub(in crate::auth) fn find_approved_anthropic_oauth_tokens(
    source: ExternalAuthSource,
    matches: impl Fn(&ExternalOAuthTokens) -> bool,
) -> Option<ExternalOAuthTokens> {
    if !source_allowed(source) {
        return None;
    }
    let Ok(auth) = load_auth_value(source) else {
        return None;
    };
    let holds = |entry: &Value| extract_oauth_tokens(source, entry).filter(&matches);
    if source == ExternalAuthSource::OpenClaw
        && let Some(profiles) = auth.get("profiles").and_then(Value::as_object)
    {
        return profiles.iter().find_map(|(id, entry)| {
            let provider = entry
                .get("provider")
                .and_then(Value::as_str)
                .or_else(|| id.split(':').next());
            if matches!(provider, Some("anthropic" | "claude")) {
                holds(entry)
            } else {
                None
            }
        });
    }
    ["anthropic", "claude"].iter().find_map(|key| {
        if source == ExternalAuthSource::Hermes {
            auth.get("credential_pool")
                .and_then(|pool| pool.get(*key))
                .and_then(Value::as_array)
                .and_then(|entries| entries.iter().find_map(holds))
                .or_else(|| {
                    auth.get("providers")
                        .and_then(|providers| providers.get(*key))
                        .and_then(holds)
                })
        } else {
            auth.get(*key).and_then(holds)
        }
    })
}

pub fn source_has_anthropic_oauth(source: ExternalAuthSource) -> bool {
    source_contains_oauth_provider(source, &["anthropic", "claude"]).unwrap_or(false)
}

pub fn source_api_key_envs(source: ExternalAuthSource) -> Vec<&'static str> {
    let Ok(auth) = load_auth_map(source) else {
        return Vec::new();
    };
    SUPPORTED_API_KEY_ENVS
        .iter()
        .copied()
        .filter(|env_key| {
            provider_keys_for_env(env_key).iter().any(|provider_key| {
                auth.get(*provider_key)
                    .and_then(|entry| extract_api_key(source, entry))
                    .is_some_and(|key| !key.trim().is_empty())
            })
        })
        .collect()
}

pub fn source_allowed(source: ExternalAuthSource) -> bool {
    let Ok(path) = source.path() else {
        return false;
    };

    if crate::config::Config::external_auth_source_allowed_for_path(source.source_id(), &path) {
        return true;
    }

    match source {
        ExternalAuthSource::OpenCode => {
            crate::config::Config::external_auth_source_allowed_for_path(
                crate::auth::claude::OPENCODE_AUTH_SOURCE_ID,
                &path,
            )
        }
        ExternalAuthSource::Pi | ExternalAuthSource::OpenClaw | ExternalAuthSource::Hermes => false,
    }
}

fn load_oauth_tokens_for_candidates(provider_keys: &[&str]) -> Option<ExternalOAuthTokens> {
    load_oauth_tokens_from(SOURCES, provider_keys)
}

fn load_oauth_tokens_from(
    sources: impl IntoIterator<Item = ExternalAuthSource>,
    provider_keys: &[&str],
) -> Option<ExternalOAuthTokens> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut expired: Option<ExternalOAuthTokens> = None;
    let mut rejected = None;

    for (tokens, _) in oauth_candidates(sources, provider_keys) {
        if tokens.expires_at > now_ms {
            return Some(tokens);
        }
        if provider_keys == OPENAI_OAUTH_KEYS
            && super::refresh_state::refresh_token_is_known_rejected(
                "openai",
                &tokens.refresh_token,
            )
        {
            rejected.get_or_insert(tokens);
        } else {
            expired.get_or_insert(tokens);
        }
    }

    expired.or(rejected)
}

fn oauth_candidates<'a>(
    sources: impl IntoIterator<Item = ExternalAuthSource> + 'a,
    provider_keys: &'a [&'a str],
) -> impl Iterator<Item = (ExternalOAuthTokens, ExternalAuthSource)> + 'a {
    sources
        .into_iter()
        .filter_map(|source| {
            if !source_allowed(source) {
                return None;
            }
            let Ok(auth) = load_auth_map(source) else {
                return None;
            };
            Some((source, auth))
        })
        .flat_map(move |(source, auth)| {
            provider_keys.iter().filter_map(move |key| {
                auth.get(*key)
                    .and_then(|entry| extract_oauth_tokens(source, entry))
                    .map(|tokens| (tokens, source))
            })
        })
}

fn preferred_unconsented_oauth_source_for_candidates(
    provider_keys: &[&str],
) -> Option<ExternalAuthSource> {
    SOURCES
        .into_iter()
        .filter(|source| source.path().map(|path| path.exists()).unwrap_or(false))
        .find(|source| {
            !source_allowed(*source)
                && source_contains_oauth_provider(*source, provider_keys).unwrap_or(false)
        })
}

fn source_has_supported_auth(source: ExternalAuthSource) -> bool {
    source_contains_supported_api_key(source).unwrap_or(false)
        || source_contains_oauth_provider(
            source,
            &[
                "openai-codex",
                "openai_codex",
                "openai",
                "anthropic",
                "claude",
                "google-gemini-cli",
                "gemini-cli",
                "gemini",
                "github-copilot",
                "copilot",
            ],
        )
        .unwrap_or(false)
}

fn source_contains_supported_api_key(source: ExternalAuthSource) -> Result<bool> {
    let auth = load_auth_map(source)?;
    Ok(SUPPORTED_API_KEY_ENVS.iter().any(|env_key| {
        provider_keys_for_env(env_key).iter().any(|provider_key| {
            auth.get(*provider_key)
                .and_then(|entry| extract_api_key(source, entry))
                .is_some_and(|key| !key.trim().is_empty())
        })
    }))
}

fn source_contains_oauth_provider(
    source: ExternalAuthSource,
    provider_keys: &[&str],
) -> Result<bool> {
    let auth = load_auth_map(source)?;
    Ok(provider_keys.iter().any(|provider_key| {
        auth.get(*provider_key)
            .and_then(|entry| extract_oauth_tokens(source, entry))
            .is_some()
    }))
}

fn load_api_key_from_source(source: ExternalAuthSource, env_key: &str) -> Option<String> {
    let auth = load_auth_map(source).ok()?;
    for &provider_key in provider_keys_for_env(env_key) {
        if let Some(entry) = auth.get(provider_key)
            && let Some(key) = extract_api_key(source, entry)
            && !key.trim().is_empty()
        {
            return Some(key);
        }
    }
    None
}

#[cfg(test)]
#[path = "external_tests.rs"]
mod external_tests;
