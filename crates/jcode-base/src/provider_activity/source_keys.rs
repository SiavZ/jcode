// Purpose: Turn provider labels and profile ids into ledger keys and display names.
// Invariants: Native login profiles use the key of their native provider.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity/source_keys.rs
// └── crates/jcode-base/src/provider_catalog.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider_activity/source_keys.rs
// └── crates/jcode-base/src/provider_activity.rs
// These compatible profiles exist for provider-doctor probes. Their actual
// login targets are the native providers with the same credential, unlike a
// custom compatible endpoint or the separate Gemini-compatible transport.
pub(super) const NATIVE_PROFILE_ALIASES: [(&str, &str); 3] = [
    ("openai-api", "openai:api-key"),
    ("anthropic-api", "claude:api-key"),
    ("openrouter", "openrouter"),
];

pub(crate) fn native_profile_source_key(id: &str) -> Option<&'static str> {
    NATIVE_PROFILE_ALIASES
        .iter()
        .find_map(|&(alias, key)| (id == alias).then_some(key))
}

pub(super) fn canonical_source_key(key: &str) -> &str {
    let key = key.trim();
    key.strip_prefix("openai-compatible:")
        .and_then(native_profile_source_key)
        .unwrap_or(key)
}

pub fn profile_source_key(id: &str) -> String {
    native_profile_source_key(id)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("openai-compatible:{id}"))
}

/// Ledger key for an `openai-compatible:<id>` label. Built-in ids are
/// lowercase. A `[providers.<name>]` name keeps its case, because the spend
/// recorder and the config lookup use it unchanged.
fn prefixed_profile_source_key(label: &str) -> Option<String> {
    const PREFIX: &str = "openai-compatible:";
    label
        .get(..PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(PREFIX))?;
    let id = label[PREFIX.len()..].trim();
    let id = crate::provider_catalog::openai_compatible_profile_by_id(id)
        .map_or(id, |profile| profile.id);
    (!id.is_empty()).then(|| profile_source_key(id))
}

/// A plan key is still an HTTP API key, but it is not a metered login.
/// Z.AI also supports pay-as-you-go, so it needs a route or quota check.
pub fn subscription_profile(id: &str) -> bool {
    matches!(
        id,
        "kimi"
            | "opencode-go"
            | "alibaba-coding-plan"
            | "muse-subscription"
            | "grok-build"
            | "jcode"
    )
}

/// Human-facing display name for a ledger source key, e.g.
/// `openai-compatible:deepseek` -> `DeepSeek (API key)`,
/// `claude:oauth:claude-1` -> `Anthropic (Claude) [claude-1]`.
pub fn display_name_for_source_key(source_key: &str) -> String {
    if let Some(profile_id) = source_key.strip_prefix("openai-compatible:") {
        let name = crate::provider_catalog::openai_compatible_profile_by_id(profile_id)
            .map(|profile| profile.display_name.to_string())
            .unwrap_or_else(|| profile_id.to_string());
        return format!("{} (API key)", name);
    }
    if let Some(label) = source_key.strip_prefix("claude:oauth:") {
        return format!("Anthropic (Claude) [{}]", label);
    }
    if let Some(label) = source_key.strip_prefix("openai:oauth:") {
        return format!("OpenAI (ChatGPT) [{}]", label);
    }
    match source_key {
        "claude:api-key" => "Anthropic API key".to_string(),
        "openai:api-key" => "OpenAI API key".to_string(),
        "openrouter" => "OpenRouter".to_string(),
        "jcode" => "Jcode subscription".to_string(),
        "copilot" => "GitHub Copilot".to_string(),
        "gemini" => "Google Gemini".to_string(),
        "cursor" => "Cursor".to_string(),
        "bedrock" => "AWS Bedrock".to_string(),
        "antigravity" => "Antigravity".to_string(),
        "azure-openai" => "Azure OpenAI".to_string(),
        other => {
            // Slug -> Title Case fallback.
            other
                .split('-')
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().to_string() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

/// Map a human-facing provider label (e.g. `"DeepSeek"`, `"OpenRouter"`,
/// `"NVIDIA NIM"`) plus the optional `JCODE_RUNTIME_PROVIDER` key onto a
/// ledger source key. Used by spend recorders that only know display names.
pub fn source_key_for_provider_label(label: &str, runtime_provider: Option<&str>) -> String {
    let label = label.trim();
    // An explicit login must never fall through to the API-key branches.
    // The account label itself is case-sensitive.
    if label.starts_with("claude:oauth:") || label.starts_with("openai:oauth:") {
        return label.to_owned();
    }
    let normalized = label.to_ascii_lowercase();

    // A label that is already a ledger source key names its own profile:
    // `openai-compatible:<id>` is the identity the ledger keys on, and the
    // display-name lookups below cannot recover it (the profile's display name
    // is e.g. `DeepSeek`, and the multiplexing OpenRouter slot reports the
    // transport name for every direct profile). Without this, such a label
    // falls through to the `contains("openai")` branch and is billed to
    // `openai:api-key`.
    if let Some(key) = prefixed_profile_source_key(label) {
        return key;
    }

    // OpenRouter first: the catalog also carries an `openrouter` compatible
    // profile, but the ledger treats the public aggregator as its own bucket.
    if normalized.contains("openrouter") {
        // The OpenRouter slot multiplexes direct profiles; prefer the runtime
        // provider key when it names one.
        if let Some(runtime) = runtime_provider.map(str::trim) {
            if let Some(key) = prefixed_profile_source_key(runtime) {
                return key;
            }
            if let Some(profile) = crate::provider_catalog::openai_compatible_profile_by_id(runtime)
                && native_profile_source_key(profile.id).is_none()
            {
                return profile_source_key(profile.id);
            }
        }
        return "openrouter".to_string();
    }

    // Direct OpenAI-compatible profiles, matched by id or display name.
    for profile in crate::provider_catalog::openai_compatible_profiles() {
        if normalized == profile.id || normalized == profile.display_name.to_ascii_lowercase() {
            return profile_source_key(profile.id);
        }
    }

    if normalized.contains("azure") {
        return "azure-openai".to_string();
    }
    if normalized.contains("bedrock") {
        return "bedrock".to_string();
    }
    if normalized == "openai compatible" {
        return profile_source_key(crate::provider_catalog::OPENAI_COMPAT_PROFILE.id);
    }
    if normalized.contains("anthropic") || normalized.contains("claude") {
        return "claude:api-key".to_string();
    }
    if normalized.contains("openai") {
        return "openai:api-key".to_string();
    }
    if normalized.contains("copilot") {
        return "copilot".to_string();
    }
    if normalized.contains("gemini") {
        return "gemini".to_string();
    }
    if normalized.contains("cursor") {
        return "cursor".to_string();
    }

    // Fallback: slug of the display name so unknown providers still bucket
    // consistently.
    let slug: String = normalized
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "unknown".to_string()
    } else {
        slug
    }
}
