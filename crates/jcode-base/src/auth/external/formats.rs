// Purpose: Decode provider keys, profile stores, credential pools and OAuth expiry formats from external JSON.
// Invariants: Limit key aliases to supported names, reject shell-command key values and normalize valid timestamps to milliseconds.
// Outbound module/file tree:
// crates/jcode-base/src/auth/external/formats.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/external/formats.rs
// └── crates/jcode-base/src/auth/external.rs
use super::{ExternalAuthSource, ExternalOAuthTokens};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn load_auth_value(source: ExternalAuthSource) -> Result<Value> {
    let path = crate::storage::validate_external_auth_file(&source.path()?)?;
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("Failed to parse {}", path.display()))
}

pub(super) fn load_auth_map(source: ExternalAuthSource) -> Result<HashMap<String, Value>> {
    let value = load_auth_value(source)?;
    match source {
        ExternalAuthSource::OpenCode | ExternalAuthSource::Pi => {
            // Flat `provider -> credential` maps.
            Ok(value
                .as_object()
                .map(|object| {
                    object
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default())
        }
        ExternalAuthSource::OpenClaw => Ok(flatten_openclaw_auth_store(&value)),
        ExternalAuthSource::Hermes => Ok(flatten_hermes_auth_store(&value)),
    }
}

/// OpenClaw historically used the flat pi-style `provider -> credential` map,
/// but its current store is `auth-profiles.json`:
///
/// ```json
/// {
///   "version": 1,
///   "profiles": {
///     "openai:default": { "type": "oauth", "provider": "openai", "access": ..., "refresh": ..., "expires": ... },
///     "openrouter:default": { "type": "api_key", "provider": "openrouter", "key": "..." }
///   }
/// }
/// ```
///
/// Normalize both shapes to a flat `provider -> credential` map. Profile
/// entries keep the pi-style credential fields, so the shared extractors work
/// unchanged. When several profiles exist for one provider, the `<provider>:default`
/// profile wins; otherwise the first seen is kept.
fn flatten_openclaw_auth_store(value: &Value) -> HashMap<String, Value> {
    let Some(object) = value.as_object() else {
        return HashMap::new();
    };
    let Some(profiles) = object.get("profiles").and_then(Value::as_object) else {
        // Legacy flat map.
        return object
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
    };

    let mut map: HashMap<String, Value> = HashMap::new();
    for (profile_id, entry) in profiles {
        let provider = entry
            .get("provider")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| profile_id.split(':').next().map(ToOwned::to_owned));
        let Some(provider) = provider else { continue };
        let is_default = profile_id.ends_with(":default") || !profile_id.contains(':');
        if is_default || !map.contains_key(&provider) {
            map.insert(provider, entry.clone());
        }
    }
    map
}

/// Hermes persists credentials in a nested store:
///
/// ```json
/// {
///   "version": 1,
///   "active_provider": "anthropic",
///   "credential_pool": { "<provider>": [ { "auth_type": ..., "access_token": ... }, ... ] },
///   "providers": { "<provider>": { ...singleton state... } }
/// }
/// ```
///
/// Normalize it to a flat `provider -> representative credential` map so the
/// shared extraction logic can treat it like the other sources. The highest
/// priority (first) credential-pool entry wins; legacy `providers.<id>` blocks
/// are used only when the pool has no entry for that provider.
fn flatten_hermes_auth_store(value: &Value) -> HashMap<String, Value> {
    let mut map: HashMap<String, Value> = HashMap::new();

    if let Some(providers) = value.get("providers").and_then(Value::as_object) {
        for (provider, state) in providers {
            map.insert(provider.clone(), state.clone());
        }
    }

    if let Some(pool) = value.get("credential_pool").and_then(Value::as_object) {
        for (provider, entries) in pool {
            if let Some(first) = entries.as_array().and_then(|entries| entries.first()) {
                // Credential-pool entries are authoritative over legacy blocks.
                map.insert(provider.clone(), first.clone());
            }
        }
    }

    map
}

pub(super) fn extract_api_key(source: ExternalAuthSource, entry: &Value) -> Option<String> {
    let object = entry.as_object()?;
    match source {
        ExternalAuthSource::OpenCode => {
            if object.get("type")?.as_str()? != "api" {
                return None;
            }
            object
                .get("key")?
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        }
        ExternalAuthSource::Pi | ExternalAuthSource::OpenClaw => {
            if object.get("type")?.as_str()? != "api_key" {
                return None;
            }
            resolve_pi_api_key_value(object.get("key")?.as_str()?)
        }
        ExternalAuthSource::Hermes => {
            // Hermes stores API keys as credential-pool entries whose
            // `auth_type` is `api_key` and whose literal key lives in
            // `access_token`.
            if object.get("auth_type")?.as_str()? != "api_key" {
                return None;
            }
            object
                .get("access_token")?
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        }
    }
}

fn resolve_pi_api_key_value(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('!') {
        return None;
    }

    if let Ok(value) = jcode_env::var(raw) {
        let value = value.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }

    Some(raw.to_string())
}

pub(super) fn extract_oauth_tokens(
    source: ExternalAuthSource,
    entry: &Value,
) -> Option<ExternalOAuthTokens> {
    match source {
        ExternalAuthSource::OpenCode | ExternalAuthSource::Pi | ExternalAuthSource::OpenClaw => {
            extract_oauth_tokens_pi_style(entry)
        }
        ExternalAuthSource::Hermes => extract_oauth_tokens_hermes_style(entry),
    }
}

/// OpenCode / pi / OpenClaw share the `{ type: "oauth", access, refresh,
/// expires }` shape (epoch milliseconds in `expires`).
fn extract_oauth_tokens_pi_style(entry: &Value) -> Option<ExternalOAuthTokens> {
    let object = entry.as_object()?;
    let token_type = object.get("type").and_then(Value::as_str);
    if let Some(token_type) = token_type
        && token_type != "oauth"
    {
        return None;
    }

    let access_token = object.get("access")?.as_str()?.trim().to_string();
    let refresh_token = object.get("refresh")?.as_str()?.trim().to_string();
    let expires_at = object.get("expires")?.as_i64()?;

    if access_token.is_empty() || refresh_token.is_empty() {
        return None;
    }

    Some(ExternalOAuthTokens {
        access_token,
        refresh_token,
        expires_at,
    })
}

/// Hermes credential-pool entries use `access_token` / `refresh_token` and
/// store the expiry either as `expires_at_ms` (epoch milliseconds) or
/// `expires_at` (RFC 3339 string). `auth_type` distinguishes OAuth entries
/// (`oauth_device_code`, `oauth_external`, `oauth_minimax`) from API keys.
fn extract_oauth_tokens_hermes_style(entry: &Value) -> Option<ExternalOAuthTokens> {
    let object = entry.as_object()?;
    if let Some(auth_type) = object.get("auth_type").and_then(Value::as_str)
        && !auth_type.starts_with("oauth")
    {
        return None;
    }

    let access_token = object.get("access_token")?.as_str()?.trim().to_string();
    let refresh_token = object
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let expires_at = hermes_expires_at_ms(object)?;

    if access_token.is_empty() || refresh_token.is_empty() {
        return None;
    }

    Some(ExternalOAuthTokens {
        access_token,
        refresh_token,
        expires_at,
    })
}

fn hermes_expires_at_ms(object: &serde_json::Map<String, Value>) -> Option<i64> {
    if let Some(ms) = object.get("expires_at_ms").and_then(Value::as_i64) {
        return Some(ms);
    }
    if let Some(text) = object.get("expires_at").and_then(Value::as_str)
        && let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(text.trim())
    {
        return Some(parsed.timestamp_millis());
    }
    None
}

pub(super) const SUPPORTED_API_KEY_ENVS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "AZURE_OPENAI_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "MISTRAL_API_KEY",
    "GROQ_API_KEY",
    "CEREBRAS_API_KEY",
    "BELVEDIR_API_KEY",
    "XAI_API_KEY",
    "OPENROUTER_API_KEY",
    "CONIFER_API_KEY",
    "AI_GATEWAY_API_KEY",
    "ZHIPU_API_KEY",
    "ZAI_API_KEY",
    "OPENCODE_API_KEY",
    "OPENCODE_GO_API_KEY",
    "HF_TOKEN",
    "KIMI_API_KEY",
    "MINIMAX_API_KEY",
    "MINIMAX_CN_API_KEY",
    "NEBIUS_API_KEY",
    "SCALEWAY_API_KEY",
    "STACKIT_API_KEY",
    "TOGETHER_API_KEY",
    "DEEPINFRA_API_KEY",
    "FIREWORKS_API_KEY",
    "NOVITA_API_KEY",
    "CHUTES_API_KEY",
    "BASETEN_API_KEY",
    "CORTECS_API_KEY",
    "COMTEGRA_API_KEY",
    "DEEPSEEK_API_KEY",
    "FIRMWARE_API_KEY",
    "MOONSHOT_API_KEY",
    "PERPLEXITY_API_KEY",
    "BAILIAN_CODING_PLAN_API_KEY",
];

pub(super) fn provider_keys_for_env(env_key: &str) -> &'static [&'static str] {
    match env_key {
        "ANTHROPIC_API_KEY" => &["anthropic", "claude"],
        "AZURE_OPENAI_API_KEY" => &["azure-openai-responses", "azure", "azure-openai"],
        "OPENAI_API_KEY" => &["openai", "openai-api"],
        "GEMINI_API_KEY" => &["google", "gemini"],
        "MISTRAL_API_KEY" => &["mistral"],
        "GROQ_API_KEY" => &["groq"],
        "CEREBRAS_API_KEY" => &["cerebras"],
        "BELVEDIR_API_KEY" => &["belvedir"],
        "XAI_API_KEY" => &["xai"],
        "OPENROUTER_API_KEY" => &["openrouter"],
        "CONIFER_API_KEY" => &["conifer"],
        "AI_GATEWAY_API_KEY" => &["vercel-ai-gateway"],
        "ZHIPU_API_KEY" | "ZAI_API_KEY" => &["zai"],
        "OPENCODE_API_KEY" => &["opencode"],
        "OPENCODE_GO_API_KEY" => &["opencode-go", "opencode"],
        "HF_TOKEN" => &["huggingface"],
        "KIMI_API_KEY" => &["kimi-coding", "kimi", "moonshot"],
        "MINIMAX_API_KEY" => &["minimax"],
        "MINIMAX_CN_API_KEY" => &["minimax-cn"],
        "NEBIUS_API_KEY" => &["nebius"],
        "SCALEWAY_API_KEY" => &["scaleway"],
        "STACKIT_API_KEY" => &["stackit"],
        "TOGETHER_API_KEY" => &["togetherai", "together-ai", "together"],
        "DEEPINFRA_API_KEY" => &["deepinfra"],
        "FIREWORKS_API_KEY" => &["fireworks"],
        "NOVITA_API_KEY" => &["novita", "novita-ai", "novita.ai"],
        "CHUTES_API_KEY" => &["chutes"],
        "BASETEN_API_KEY" => &["baseten"],
        "CORTECS_API_KEY" => &["cortecs"],
        "COMTEGRA_API_KEY" => &["comtegra", "cgc"],
        "DEEPSEEK_API_KEY" => &["deepseek"],
        "FIRMWARE_API_KEY" => &["firmware"],
        "MOONSHOT_API_KEY" => &["moonshotai", "moonshot"],
        "PERPLEXITY_API_KEY" => &["perplexity"],
        "BAILIAN_CODING_PLAN_API_KEY" => &["alibaba-coding-plan", "bailian"],
        _ => &[],
    }
}
