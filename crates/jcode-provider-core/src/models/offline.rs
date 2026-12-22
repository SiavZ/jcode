// Purpose: Supply ordered Claude and OpenAI fallback lists, default model IDs and the API-only GPT Pro classifier.
// Invariants: Flagship defaults lead their lists. Browser routes stay separate and API-only checks also recognize suffixed Pro model IDs.
// Outbound module/file tree:
// crates/jcode-provider-core/src/models/offline.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-provider-core/src/models/offline.rs
// ├── crates/jcode-provider-core/src/anthropic/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/model_names/tests.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/chatgpt_web_tests.rs
// ├── crates/jcode-provider-core/src/models/tests.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── verification/model_routing/catalogs.rs
// ├── verification/model_routing/check.py
// └── verification/model_routing/test_check.py
/// Quality-first default for Claude-capable routes.
pub const DEFAULT_CLAUDE_MODEL: &str = "claude-opus-5-6";

/// Quality-first default for OpenAI-capable routes.
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6.1-sol";

/// Available Claude models used by model lists and provider routing.
///
/// NOTE: The Mythos preview family was retired by Anthropic and 404s, so it is
/// intentionally NOT listed here. `claude-fable-5` was briefly retired but is
/// live again. Opus 5.5 launched 2026-09-22 and `claude-fable-5-2` on
/// 2026-11-09. The list is curated best-first;
/// position 0 is the flagship used for post-login default selection.
pub const ALL_CLAUDE_MODELS: &[&str] = &[
    DEFAULT_CLAUDE_MODEL,
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-fable-5",
    "claude-opus-4-8",
    "claude-opus-4-6",
    "claude-opus-4-6[1m]",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
    "claude-sonnet-5",
    "claude-sonnet-4-6",
    "claude-sonnet-4-6[1m]",
    "claude-haiku-5-5",
    "claude-haiku-4-5",
    "claude-opus-4-5",
    "claude-sonnet-4-5",
    "claude-sonnet-4-20250514",
];

/// GPT Pro reasoning models. These are exposed only on the OpenAI platform
/// API (`api.openai.com` with an `OPENAI_API_KEY`); the ChatGPT/Codex OAuth
/// backend rejects them ("not supported when using Codex with a ChatGPT
/// account"). Keep them in their own list so the OAuth-scoped Codex catalog
/// can never hide them from the picker and so route building can mark them
/// API-key-only.
pub const OPENAI_API_ONLY_PRO_MODELS: &[&str] = &[
    "gpt-5.6-pro",
    "gpt-5.5-pro",
    "gpt-5.4-pro",
    "gpt-5.2-pro",
    "gpt-5-pro",
];

/// True when `model` is a GPT Pro model that only works with an OpenAI
/// platform API key (never ChatGPT/Codex OAuth).
pub fn is_openai_api_only_pro_model(model: &str) -> bool {
    let trimmed = model.trim();
    OPENAI_API_ONLY_PRO_MODELS
        .iter()
        .any(|pro| trimmed.eq_ignore_ascii_case(pro))
        || (trimmed.len() > 4
            && OPENAI_API_ONLY_PRO_MODELS
                .iter()
                .any(|pro| trimmed.to_ascii_lowercase().starts_with(&format!("{pro}-"))))
}

/// Curated API/OAuth fallback models. Browser routes are discovered separately.
pub const ALL_OPENAI_MODELS: &[&str] = &[
    // GPT-6 Astra: newest OpenAI flagship (live on api.openai.com and
    // OpenRouter as of 2026-09). Listed explicitly because the frontier
    // auto-promoter only accepts bare numeric ids and would skip the suffix.
    // GPT-6.1 Sol (2026-10-16): latest generation and the default.
    DEFAULT_OPENAI_MODEL,
    "gpt-6.3-astra",
    "gpt-6-astra",
    "gpt-5.6-sol",
    "gpt-5.6-pro",
    "gpt-5.6",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-5.5-pro",
    "gpt-5.5",
    "gpt-5.4",
    "gpt-5.4-pro",
    "gpt-5.3-codex",
    "gpt-5.3-codex-spark",
    "gpt-5.2-chat-latest",
    "gpt-5.2-codex",
    "gpt-5.2-pro",
    "gpt-5.1-codex-mini",
    "gpt-5.1-codex-max",
    "gpt-5.2",
    "gpt-5.1-chat-latest",
    "gpt-5.1",
    "gpt-5.1-codex",
    "gpt-5-chat-latest",
    "gpt-5-codex",
    "gpt-5-codex-mini",
    "gpt-5-pro",
    "gpt-5-mini",
    "gpt-5-nano",
    "gpt-5",
];
