// Purpose: Map login aliases, Azure spellings and compatible profile descriptors to canonical authentication IDs.
// Invariants: Resolve static metadata once and keep import and non-model identities outside route selection.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// └── crates/jcode-base/src/auth/lifecycle_tests/ranking/providers.rs
pub fn normalized_auth_provider_id(provider_hint: Option<&str>) -> Option<&'static str> {
    let provider = provider_hint?.trim();
    if provider.eq_ignore_ascii_case("azure")
        || provider.eq_ignore_ascii_case("azure-openai")
        || provider.eq_ignore_ascii_case("azure openai")
    {
        Some("azure-openai")
    } else {
        let descriptor = jcode_provider_metadata::resolve_login_provider(provider)?;
        match descriptor.target {
            jcode_provider_metadata::LoginProviderTarget::OpenAiCompatible(profile) => {
                Some(profile.id)
            }
            _ => normalized_login_provider_id(descriptor.id),
        }
    }
}

pub(super) fn normalized_login_provider_id(provider_id: &str) -> Option<&'static str> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "anthropic" => Some("claude"),
        "anthropic-api" | "claude-api" | "anthropic-key" | "claude-key" => Some("claude-api"),
        "openai" => Some("openai"),
        "openai-api" | "openai-key" | "openai-apikey" | "openai-platform" | "platform-openai" => {
            Some("openai-api")
        }
        "openrouter" => Some("openrouter"),
        "jcode" | "subscription" | "jcode-subscription" => Some("jcode"),
        "grok-build" => Some("grok-build"),
        "claude-code" | "claude_code" | "claude-code-cli" => Some("claude-code"),
        "bedrock" | "aws-bedrock" | "aws_bedrock" => Some("bedrock"),
        "cursor" => Some("cursor"),
        "copilot" => Some("copilot"),
        "gemini" => Some("gemini"),
        "antigravity" => Some("antigravity"),
        _ => None,
    }
}
