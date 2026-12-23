// Purpose: Supply ordered offline model lists, classify provider hints and browser IDs, and estimate open-weight context windows.
// Invariants: Provider hints take precedence over name inference. Browser identifiers require a safe canonical suffix and remain separate from API model lists.
// Outbound module/file tree:
// crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/chatgpt_web_tests.rs
// ├── crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-core/src/models/offline.rs
// └── crates/jcode-provider-core/src/models/tests.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider_catalog/static_models.rs
// ├── crates/jcode-base/src/provider_catalog_tests/models.rs
// ├── crates/jcode-base/src/provider_catalog_tests_additional_tests.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/models/chatgpt_web_tests.rs
// ├── crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-core/src/models/tests.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider/runtime.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// └── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
mod offline;
pub use offline::{
    ALL_CLAUDE_MODELS, ALL_OPENAI_MODELS, DEFAULT_CLAUDE_MODEL, DEFAULT_OPENAI_MODEL,
    OPENAI_API_ONLY_PRO_MODELS, is_openai_api_only_pro_model,
};

/// First alternative for a ChatGPT login whose plan excludes the bootstrap model.
pub const CHATGPT_PLAN_ALTERNATIVE: &str = "gpt-6-luna";

/// Only constructed by the tenant transport for a pre-stream HTTP rejection.
/// Never use matching provider prose as permission to resubmit a turn.
#[derive(Debug)]
pub struct ChatGptModelUnavailable;

impl std::fmt::Display for ChatGptModelUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This model isn't available on your ChatGPT account. Use /model to choose an available model, then resend.")
    }
}

impl std::error::Error for ChatGptModelUnavailable {}

/// Historical browser route ID retained for compatibility, not an assertion
/// that the current ChatGPT picker offers this model.
pub const CHATGPT_WEB_MODEL: &str = "gpt-5.6-pro[web]";

/// Recognize canonical browser route identifiers, not upstream API slugs.
pub fn is_chatgpt_web_model(model: &str) -> bool {
    if model.len() > 96 {
        return false;
    }
    let Some(stem) = model.strip_suffix("[web]") else {
        return false;
    };
    let (stem, allow_dots) = if let Some(stem) = stem.strip_prefix("gpt-") {
        (stem, true)
    } else if let Some(stem) = stem.strip_prefix('o') {
        (stem, false)
    } else {
        return false;
    };
    let mut parts = stem.split('-');
    let version = parts.next().unwrap_or_default();
    !version.is_empty()
        && (allow_dots || !version.contains('.'))
        && version
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts.all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Convert an observed picker label to a safe local route ID. This does not
/// assert that the label corresponds to any particular response dataset slug.
pub fn normalize_chatgpt_web_model_label(label: &str) -> Option<String> {
    if label.len() > 90 || label.chars().any(char::is_control) {
        return None;
    }
    let model = format!(
        "{}[web]",
        label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase()
    );
    is_chatgpt_web_model(&model).then_some(model)
}

#[cfg(test)]
mod chatgpt_web_tests;

#[cfg(test)]
mod gpt_5_6_catalog_tests {
    use super::*;

    #[test]
    fn openai_catalog_exposes_the_complete_gpt_5_6_family() {
        for model in [
            "gpt-6-astra",
            "gpt-5.6-sol",
            "gpt-5.6-pro",
            "gpt-5.6",
            "gpt-5.6-terra",
            "gpt-5.6-luna",
        ] {
            assert!(ALL_OPENAI_MODELS.contains(&model), "missing {model}");
        }
        assert!(is_openai_api_only_pro_model("gpt-5.6-pro"));
        assert!(!is_openai_api_only_pro_model("gpt-5.6-sol"));
        assert_eq!(DEFAULT_OPENAI_MODEL, "gpt-6.1-sol");
        assert_eq!(ALL_OPENAI_MODELS[0], "gpt-6.1-sol");
    }
}

/// Default context window size when model-specific data isn't known.
pub const DEFAULT_CONTEXT_LIMIT: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCapabilities {
    pub provider: Option<String>,
    pub context_window: Option<usize>,
}

fn normalize_provider_id(provider: &str) -> String {
    provider.trim().to_ascii_lowercase()
}

pub fn provider_key_from_hint(provider_hint: Option<&str>) -> Option<&'static str> {
    let normalized = normalize_provider_id(provider_hint?);
    match normalized.as_str() {
        "anthropic" | "claude" => Some("claude"),
        "openai" => Some("openai"),
        "openrouter" => Some("openrouter"),
        "copilot" | "github copilot" => Some("copilot"),
        "antigravity" => Some("antigravity"),
        "gemini" | "google gemini" => Some("gemini"),
        "cursor" => Some("cursor"),
        _ => None,
    }
}

/// Transient rows from a loading picker are not upstream model identifiers.
/// Match only the UI labels, not providers whose actual model IDs contain
/// words like `loading` or `refreshing`.
pub fn is_model_picker_placeholder(model: &str) -> bool {
    let model = model.trim();
    let Some(label) = model
        .strip_suffix('…')
        .or_else(|| model.strip_suffix("..."))
    else {
        return false;
    };
    [
        "loading models",
        "refreshing models",
        "updating model list",
        "refreshing model list",
    ]
    .iter()
    .any(|name| label.trim_end().eq_ignore_ascii_case(name))
}

pub fn is_listable_model_name(model: &str) -> bool {
    let trimmed = model.trim();
    !trimmed.is_empty()
        && !matches!(trimmed, "copilot models" | "openrouter models")
        && !is_model_picker_placeholder(trimmed)
}

#[test]
fn picker_placeholders_are_not_catalog_entries() {
    for label in [
        "Loading models…",
        " loading models... ",
        "Updating model list…",
    ] {
        assert!(!is_listable_model_name(label));
    }
    for model in ["gpt-future-2099", "loading-models", "loading models v2"] {
        assert!(is_listable_model_name(model));
    }
}

/// Return the static provider class for a built-in model name.
///
/// Root providers may layer runtime-only provider catalogs on top of this.
pub fn provider_for_model_with_hint(
    model: &str,
    provider_hint: Option<&str>,
) -> Option<&'static str> {
    if let Some(provider) = provider_key_from_hint(provider_hint) {
        return Some(provider);
    }

    let model = model.trim();
    if model.contains('@') {
        Some("openrouter")
    } else if ALL_CLAUDE_MODELS.contains(&model) {
        Some("claude")
    } else if ALL_OPENAI_MODELS.contains(&model) || is_chatgpt_web_model(model) {
        Some("openai")
    } else if model.contains('/') {
        Some("openrouter")
    } else if model.starts_with("claude-") {
        Some("claude")
    } else if model.starts_with("gpt-") {
        Some("openai")
    } else if model.starts_with("gemini-") {
        Some("gemini")
    } else {
        None
    }
}

pub fn provider_for_model(model: &str) -> Option<&'static str> {
    provider_for_model_with_hint(model, None)
}

/// Best-effort context window for well-known open-weight model families.
///
/// Keyed on the canonical (lowercased, slash-stripped) model id so the same
/// family resolves consistently regardless of which gateway serves it and how
/// it spells version numbers (`glm-4.7`, `glm-47`, `glm-4p7`). Values reflect
/// each family's published context window; a live `/v1/models` catalog or an
/// explicit user `context_window` config overrides these upstream.
pub fn open_weight_family_context_limit(model: &str) -> Option<usize> {
    let m = model;

    // --- Z.AI GLM family ---
    if m.contains("glm") {
        // GLM-5.2 and GLM-5.3 support a 1M-token context window.
        if m.contains("glm-5.2")
            || m.contains("glm-5.3")
            || m.contains("glm-52")
            || m.contains("glm-53")
            || m.contains("glm-5p2")
            || m.contains("glm-5p3")
        {
            return Some(1_000_000);
        }
        // GLM-5 / GLM-5.1 and GLM-4.6 / GLM-4.7: 200K context.
        if m.contains("glm-5")
            || m.contains("glm-4.7")
            || m.contains("glm-47")
            || m.contains("glm-4p7")
            || m.contains("glm-4-7")
            || m.contains("glm-4.6")
            || m.contains("glm-46")
            || m.contains("glm-4p6")
        {
            return Some(200_000);
        }
        // GLM-4.5 and earlier GLM-4: 128K context.
        if m.contains("glm-4") {
            return Some(128_000);
        }
    }

    // --- DeepSeek (check V4 before V3 so the more specific match wins) ---
    // DeepSeek renamed `deepseek-v4-flash` to `deepseek-flash` (the versioned id
    // still works as a hidden alias upstream but is no longer listed by
    // /v1/models). `deepseek-v4-pro` kept its name. Match the renamed Flash id
    // too, otherwise it silently dropped to the generic 200K default.
    if m.contains("deepseek-v4") || m.contains("deepseek-flash") {
        return Some(1_000_000);
    }
    if m.contains("deepseek-v3.2") || m.contains("deepseek-v3p2") || m.contains("deepseek-v3-2") {
        return Some(163_840);
    }
    if m.contains("deepseek-v3") {
        return Some(131_072);
    }

    // --- Moonshot Kimi family ---
    // Kimi Code serves the flagship under the bare id `k3` (no `kimi` in the
    // id), so match the bare `k<n>` shape too (issue #577).
    if m.contains("kimi") || is_bare_kimi_id(m) {
        // An explicit `-256k` variant overrides the family default.
        if m.ends_with("-256k") {
            return Some(262_144);
        }
        // K3 and newer ship a 1M window; K2 and earlier are 256K.
        if kimi_generation(m).is_some_and(|generation| generation >= 3) {
            return Some(1_048_576);
        }
        return Some(262_144);
    }

    // --- MiniMax M2 family: 204,800 context ---
    if m.contains("minimax") {
        return Some(204_800);
    }

    // --- Celeris celeris-1: 131,072 total (prompt + completion) window ---
    if m.contains("celeris") {
        return Some(131_072);
    }

    // --- Xiaomi MiMo V2.6 (Pro, Flash, Ultraspeed): 1 Mi tokens (issue #1401) ---
    if m.contains("mimo-v2.6") || m.contains("mimo-v2-6") {
        return Some(1_048_576);
    }

    // --- Xiaomi MiMo V2 family: 256K context ---
    if m.contains("mimo") {
        return Some(262_144);
    }

    // --- Meta Muse Spark family: 1 Mi tokens ---
    if m.contains("muse-spark") {
        return Some(1_048_576);
    }

    // --- Alibaba GTE-Qwen2 retrieval models: 32K context ---
    if m.contains("gte-qwen") {
        return Some(32_768);
    }
    // --- Alibaba Qwen3 / Qwen3.5 family: 256K context ---
    if m.contains("qwen3") || m.contains("qwen-3") {
        return Some(262_144);
    }

    // --- OpenAI gpt-oss open weights: 131K context ---
    if m.contains("gpt-oss") {
        return Some(131_072);
    }

    // --- Meta Llama 3.x: 128K context ---
    if m.contains("llama-3") {
        return Some(131_072);
    }

    // --- Nous Hermes 4 (Llama-based): 128K context ---
    if m.contains("hermes-4") {
        return Some(131_072);
    }

    // --- Google Gemma 3: 128K context ---
    if m.contains("gemma-3") {
        return Some(131_072);
    }

    // --- Mistral small 3.x: 128K context ---
    if m.contains("mistral-small-3") {
        return Some(131_072);
    }

    // --- xAI grok-code-fast: 256K context ---
    if m.contains("grok-code-fast") {
        return Some(256_000);
    }

    // --- Perplexity Sonar: 128K context ---
    if m.contains("sonar") {
        return Some(128_000);
    }

    None
}

/// Whether `model` is a bare Moonshot Kimi id like `k2`, `k3`, or `k3-turbo`,
/// as served by `api.kimi.com/coding` without the `kimi` prefix.
fn is_bare_kimi_id(model: &str) -> bool {
    let Some(rest) = model.strip_prefix('k') else {
        return false;
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return false;
    }
    // Only a version suffix may follow the digits (`k3`, `k3-turbo`, `k2.5`).
    matches!(
        rest[digits.len()..].chars().next(),
        None | Some('-') | Some('.')
    )
}

/// Parse the Kimi generation number from ids like `kimi-k2`, `k3`, `kimi-k3-turbo`.
fn kimi_generation(model: &str) -> Option<u32> {
    let bytes = model.as_bytes();
    for (index, window) in bytes.windows(2).enumerate() {
        if window[0] != b'k' || !window[1].is_ascii_digit() {
            continue;
        }
        // Require a word boundary before the `k` so `mk4` style ids don't match.
        if index > 0 && (bytes[index - 1].is_ascii_alphanumeric()) {
            continue;
        }
        let digits: String = model[index + 1..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        return digits.parse().ok();
    }
    None
}

mod context;
pub use context::{
    context_limit_for_model, context_limit_for_model_with_provider,
    context_limit_for_model_with_provider_and_cache,
};

/// Normalize a Copilot-style model name to the canonical form used by our
/// provider model lists. Copilot uses dots in version numbers (e.g.
/// `claude-opus-4.6`) while canonical lists use hyphens (`claude-opus-4-6`).
/// Returns None if no normalization is needed (model already canonical or unknown).
pub fn normalize_copilot_model_name(model: &str) -> Option<&'static str> {
    for canonical in ALL_CLAUDE_MODELS.iter().chain(ALL_OPENAI_MODELS.iter()) {
        if *canonical == model {
            return None;
        }
    }
    let normalized = model.replace('.', "-");
    ALL_CLAUDE_MODELS
        .iter()
        .chain(ALL_OPENAI_MODELS.iter())
        .find(|canonical| **canonical == normalized)
        .copied()
}

#[cfg(test)]
mod tests;
