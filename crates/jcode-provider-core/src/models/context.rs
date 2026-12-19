// Purpose: Combine provider hints, cached limits, Claude version rules and family fallbacks to resolve model context capacity.
// Invariants: Copilot uses its own metadata. Verified native Claude limits precede optimistic guesses and foreign IDs on custom endpoints respect configured limits.
// Outbound module/file tree:
// crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// └── crates/jcode-provider-core/src/models.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/tests.rs
// ├── crates/jcode-provider-core/src/provider.rs
// └── crates/jcode-provider-core/src/provider/runtime.rs
use super::{
    normalize_provider_id, open_weight_family_context_limit, provider_for_model,
    provider_key_from_hint,
};

fn model_id_for_capability_lookup(model: &str, provider: Option<&str>) -> (String, bool) {
    let normalized = model.trim().to_ascii_lowercase();
    let (base, is_1m) = crate::model_id::split_long_context(&normalized);

    let lookup = if matches!(provider, Some("openrouter")) || base.contains('/') {
        crate::model_id::slash_base(base).to_string()
    } else {
        base.to_string()
    };

    (lookup, is_1m)
}

fn copilot_context_limit_for_model(model: &str) -> usize {
    match model {
        "claude-sonnet-4" | "claude-sonnet-4-6" | "claude-sonnet-4.6" => 128_000,
        "claude-opus-4-6" | "claude-opus-4.6" | "claude-opus-4.6-fast" => 200_000,
        "claude-opus-4.5" | "claude-opus-4-5" => 200_000,
        "claude-sonnet-4.5" | "claude-sonnet-4-5" => 200_000,
        "claude-haiku-4.5" | "claude-haiku-4-5" => 200_000,
        "gpt-4o" | "gpt-4o-mini" => 128_000,
        m if m.starts_with("gpt-4o") => 128_000,
        m if m.starts_with("gpt-4.1") => 128_000,
        m if m.starts_with("gpt-5") => 128_000,
        "o3-mini" | "o4-mini" => 128_000,
        m if m.starts_with("gemini-2.0-flash") => 1_000_000,
        m if m.starts_with("gemini-2.5") => 1_000_000,
        m if m.starts_with("gemini-3") => 1_000_000,
        m if m.starts_with("gemini-4") => 1_000_000,
        _ => 128_000,
    }
}

/// Whether `model` is a Claude id whose long-context behavior
/// [`crate::anthropic::anthropic_context_mode`] can classify.
///
/// This deliberately accepts *any* versioned `claude-*` id rather than a
/// hardcoded prefix list: the classifier itself is version-aware and defaults
/// optimistically for new generations, so newly released Claude models no
/// longer silently fall through to the 200K default (issues #450, #577, #578).
/// Unversioned/unknown-shaped ids still fall through to the dynamic cache.
fn base_is_known_claude_model(base: &str) -> bool {
    let normalized = base.to_ascii_lowercase();
    if !normalized.starts_with("claude") {
        return false;
    }
    crate::anthropic::claude_id_has_parseable_version(&normalized)
}

pub fn context_limit_for_model_with_provider_and_cache(
    model: &str,
    provider_hint: Option<&str>,
    cached_context_limit: impl Fn(&str) -> Option<usize>,
) -> Option<usize> {
    let raw_model_had_vendor_prefix = model.contains('/');
    // A custom OpenAI-compatible endpoint can serve ids that carry another
    // vendor's name: `anthropic/claude-sonnet-4` behind an endpoint configured
    // as `deepseek` is still a Claude-named id, but the window that matters is
    // the endpoint's. The static Claude table is only authoritative when the
    // endpoint is Anthropic itself or a routing gateway that labels its ids
    // `vendor/model`. Anywhere else the configured or catalogued value must be
    // honoured, which the comment on `cached_context_limit` already promises.
    let endpoint_is_anthropic_or_gateway = match provider_hint {
        Some(hint) => matches!(
            normalize_provider_id(hint).as_str(),
            "anthropic"
                | "claude"
                | "openai"
                | "openrouter"
                | "copilot"
                | "github copilot"
                | "antigravity"
                | "gemini"
                | "google gemini"
                | "cursor"
        ),
        None => true,
    };
    let foreign_ids_on_custom_endpoint =
        raw_model_had_vendor_prefix && !endpoint_is_anthropic_or_gateway;
    let provider = provider_key_from_hint(provider_hint).or_else(|| provider_for_model(model));
    let (model, is_1m) = model_id_for_capability_lookup(model, provider);
    let model = model.as_str();

    if matches!(provider, Some("copilot")) {
        if let Some(limit) = crate::copilot_model_metadata(model)
            .and_then(|metadata| metadata.context_window)
            .filter(|limit| *limit > 0)
        {
            return Some(limit);
        }
        return Some(copilot_context_limit_for_model(model));
    }

    // Claude models: classify long-context behavior centrally. For generations
    // verified against the live API this is authoritative, because the live
    // catalog's `max_input_tokens` over-advertises 1M for models that are
    // actually 200K-capped (e.g. `claude-sonnet-4-5`). For newer generations the
    // classification is an optimistic guess, so catalog/config data below wins
    // and the guess is only a last-resort fallback (issues #450, #577, #578).
    let claude_static_limit = base_is_known_claude_model(model).then(|| {
        let mode = crate::anthropic::anthropic_context_mode(model);
        if is_1m {
            mode.long_context_window()
        } else {
            mode.default_context_window()
        }
    });
    if !foreign_ids_on_custom_endpoint
        && claude_static_limit.is_some()
        && crate::anthropic::anthropic_context_mode_is_verified(model)
    {
        return claude_static_limit;
    }

    // Honor an explicitly configured/cached context limit before applying broad
    // model-family fallbacks (e.g. custom openai-compatible providers may serve
    // GPT-named models with different context windows). See issue #541.
    if let Some(limit) = cached_context_limit(model) {
        return Some(limit);
    }

    // Spark variant has a smaller context window than the full codex model.
    if model.starts_with("gpt-5.3-codex-spark") {
        return Some(128_000);
    }

    if model.starts_with("gpt-5.2-chat")
        || model.starts_with("gpt-5.1-chat")
        || model.starts_with("gpt-5-chat")
    {
        return Some(128_000);
    }

    // GPT-5.4, GPT-5.6, and GPT-6 families are long-context. GPT-5.5 keeps
    // the established 272K fallback unless an explicit route/catalog limit
    // overrides it above.
    if model.starts_with("gpt-5.4") || model.starts_with("gpt-5.6") || model.starts_with("gpt-6") {
        return Some(1_000_000);
    }

    // Most GPT-5.x codex/reasoning models: 272k per Codex backend API.
    if model.starts_with("gpt-5") {
        return Some(272_000);
    }

    if model.starts_with("gemini-2.0-flash")
        || model.starts_with("gemini-2.5")
        || model.starts_with("gemini-3")
        || model.starts_with("gemini-4")
    {
        return Some(1_000_000);
    }

    // Open-weight model families served by many OpenAI-compatible gateways
    // (Z.AI, Moonshot, MiniMax, Alibaba, etc.). Their `/v1/models` endpoints
    // frequently omit `context_length`, so without this classifier these models
    // fall back to the generic 200K default even when their real window is
    // larger (e.g. GLM-5.2's 1M). This is checked AFTER the dynamic cache so a
    // live catalog or user `context_window` config always wins.
    if let Some(limit) = open_weight_family_context_limit(model) {
        return Some(limit);
    }

    // Last resort for unverified Claude generations: the optimistic static
    // classification, which is far better than falling back to the 200K default.
    claude_static_limit
}

pub fn context_limit_for_model_with_provider(
    model: &str,
    provider_hint: Option<&str>,
) -> Option<usize> {
    context_limit_for_model_with_provider_and_cache(model, provider_hint, |_| None)
}

pub fn context_limit_for_model(model: &str) -> Option<usize> {
    context_limit_for_model_with_provider(model, None)
}
