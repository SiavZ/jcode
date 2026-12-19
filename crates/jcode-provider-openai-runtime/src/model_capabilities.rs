// Purpose: Classify browser routes and decide whether to offer image generation or deferred tools.
// Invariants: Codex models omit image generation. Deferred tools require a GPT version that satisfies the 5.4 capability check.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// └── crates/jcode-provider-core/src/models.rs
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_owned_request_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// └── crates/jcode-provider-openai-runtime/src/tenant.rs

pub(crate) fn is_chatgpt_web_model(model: &str) -> bool {
    jcode_provider_core::is_chatgpt_web_model(model)
}

pub(super) fn model_supports_image_generation(model_id: &str) -> bool {
    !model_id.to_ascii_lowercase().contains("codex")
}

/// Whether the hosted `image_generation` tool can be attached for `model_id`.
///
/// The Responses backend only exposes `image_generation` to general
/// ChatGPT/GPT models. Codex models (ids containing `codex`) reject unknown
/// hosted tools, so they must not receive it. See issue #369.
/// Responses `additional_tools` / deferred tool loading requires gpt-5.4 or
/// newer. Unknown model families stay eager, which is always correct.
pub(super) fn model_supports_additional_tools(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("gpt-") else {
        return false;
    };
    let version: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mut parts = version.split('.').filter(|p| !p.is_empty());
    let Some(major) = parts.next() else {
        return false;
    };
    let Ok(major) = major.parse::<u32>() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return major > 5;
    };
    match minor.parse::<u32>() {
        Ok(minor) => major > 5 || (major == 5 && minor >= 4),
        // Unknown minor versions keep the previous major-only capability rule.
        Err(_) => major > 5,
    }
}
