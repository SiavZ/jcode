// Purpose: Resolve a provider hint or infer the provider from a model ID and known catalogs.
// Invariants: An explicit recognized hint wins. Bedrock identifiers are checked before the generic slash rule.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// └── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs

/// Detect which provider a model belongs to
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
    } else if jcode_provider_core::model_id::matches_known_model(model, ALL_CLAUDE_MODELS) {
        Some("claude")
    } else if jcode_provider_core::model_id::matches_known_model(model, ALL_OPENAI_MODELS) {
        Some("openai")
    } else if crate::provider::bedrock::BedrockProvider::is_bedrock_model_id(model) {
        Some("bedrock")
    } else if model.contains('/') {
        Some("openrouter")
    } else if model.starts_with("claude-") {
        Some("claude")
    } else if model.starts_with("gpt-") {
        Some("openai")
    } else if model.starts_with("gemini-") {
        Some("gemini")
    } else if let Some(provider) = core_provider_for_model_with_hint(model, None) {
        Some(provider)
    } else if crate::provider::antigravity::is_known_model(model) {
        Some("antigravity")
    } else if cursor::is_known_model(model) {
        Some("cursor")
    } else {
        None
    }
}
