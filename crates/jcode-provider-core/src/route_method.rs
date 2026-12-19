// Purpose: Parse route API method strings while retaining profile, Claude Code instance and saved OAuth account identities.
// Invariants: Malformed account suffixes yield no label. Generic ACP and CLI methods identify Antigravity only with its provider hint.
// Outbound module/file tree:
// crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// └── crates/jcode-provider-core/src/selection/identity.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/auth_mode/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/saved_account_route_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// └── crates/jcode-tui/src/tui/app/tui_state_identity.rs
use crate::{ActiveProvider, parse_provider_hint};

/// Typed view of [`crate::ModelRoute::api_method`].
///
/// The wire format intentionally remains a string so older clients and saved
/// catalogs continue to round-trip, but routing/picker code should parse it at
/// module boundaries instead of scattering string comparisons everywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelRouteApiMethod {
    JcodeSubscription,
    ClaudeOAuth,
    AnthropicApiKey,
    OpenAIOAuth,
    OpenAIApiKey,
    OpenRouter,
    OpenAiCompatible {
        profile_id: Option<String>,
    },
    Copilot,
    Cursor,
    Bedrock,
    CodeAssistOAuth,
    GeminiApiKey,
    /// Antigravity's own transport. Legacy catalogs spell it `https`; the
    /// official agy runtime reports `acp` (and older builds `cli`). The latter
    /// two are generic words, so they only resolve here through
    /// [`ModelRouteApiMethod::parse_for_provider`] with an Antigravity label.
    Antigravity,
    RemoteCatalog,
    Current,
    GrokBuild,
    /// Claude Code CLI route. `instance` is `None` for the default instance.
    ClaudeCode {
        instance: Option<String>,
    },
    Other(String),
}

/// Account-qualified OAuth method, preserving the case-sensitive saved label.
pub fn oauth_account_label(method: &str) -> Option<&str> {
    let (base, label) = method.trim().split_once('@')?;
    if !matches!(base, "claude-oauth" | "openai-oauth")
        || label.is_empty()
        || label.contains([':', '@'])
        || label.chars().any(char::is_control)
    {
        return None;
    }
    Some(label)
}

impl ModelRouteApiMethod {
    /// The route-vocabulary api_method for a canonical dual-auth route.
    pub fn from_auth_route(route: crate::auth_mode::AuthRoute) -> Self {
        use crate::auth_mode::{AuthMode, DualAuthProvider};
        match (route.provider, route.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => Self::ClaudeOAuth,
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => Self::AnthropicApiKey,
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => Self::OpenAIOAuth,
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => Self::OpenAIApiKey,
        }
    }

    pub fn parse(value: &str) -> Self {
        let trimmed = value.trim();
        let trimmed = match (oauth_account_label(trimmed), trimmed.split_once('@')) {
            (Some(_), Some((base, _))) => base,
            _ => trimmed,
        };
        let lower = trimmed.to_ascii_lowercase();
        // Claude Code routes are checked first so the Claude auth alias table
        // can never swallow them as native Claude OAuth.
        if lower == "claude-code" {
            return Self::ClaudeCode { instance: None };
        }
        if lower.starts_with("claude-code:") {
            // Instance ids are case-sensitive slugs: keep the original casing.
            let instance = trimmed["claude-code:".len()..].trim();
            return Self::ClaudeCode {
                instance: (!instance.is_empty()).then(|| instance.to_string()),
            };
        }
        // Dual-auth (Anthropic/OpenAI OAuth-vs-API) tokens share one canonical
        // alias table so the route vocabulary never drifts from the runtime/CLI
        // vocabularies. Anything else falls through to the route-only methods.
        if let Some(route) = crate::auth_mode::AuthRoute::parse(&lower) {
            return Self::from_auth_route(route);
        }
        match lower.as_str() {
            "jcode-subscription" => Self::JcodeSubscription,
            "grok-build" | "grok-build-acp" => Self::GrokBuild,
            "openrouter" => Self::OpenRouter,
            "openai-compatible" => Self::OpenAiCompatible { profile_id: None },
            "copilot" => Self::Copilot,
            "cursor" => Self::Cursor,
            "bedrock" => Self::Bedrock,
            "code-assist-oauth" => Self::CodeAssistOAuth,
            "gemini-api-key" => Self::GeminiApiKey,
            "https" => Self::Antigravity,
            "remote-catalog" => Self::RemoteCatalog,
            "current" => Self::Current,
            _ => {
                if let Some(("openai-compatible", profile_id)) = lower.split_once(':') {
                    let profile_id = profile_id.trim();
                    Self::OpenAiCompatible {
                        profile_id: (!profile_id.is_empty()).then(|| profile_id.to_string()),
                    }
                } else {
                    Self::Other(trimmed.to_string())
                }
            }
        }
    }

    /// Parse a route's api_method in the context of the provider that emitted
    /// it. Antigravity's official ACP transport reports the generic `acp`
    /// (older agy builds: `cli`), which must keep Antigravity's runtime, pool
    /// and catalog identity instead of degrading to [`Self::Other`]. Without
    /// the provider label those words stay generic so another ACP agent is
    /// never mistaken for Antigravity.
    pub fn parse_for_provider(value: &str, provider_label: &str) -> Self {
        match Self::parse(value) {
            Self::Other(method)
                if matches!(method.to_ascii_lowercase().as_str(), "acp" | "cli")
                    && parse_provider_hint(provider_label) == Some(ActiveProvider::Antigravity) =>
            {
                Self::Antigravity
            }
            parsed => parsed,
        }
    }

    pub fn profile_id(&self) -> Option<&str> {
        match self {
            Self::OpenAiCompatible {
                profile_id: Some(profile_id),
            } => Some(profile_id.as_str()),
            _ => None,
        }
    }

    pub fn is_openai_compatible(&self) -> bool {
        matches!(self, Self::OpenAiCompatible { .. })
    }

    pub fn is_openrouter(&self) -> bool {
        matches!(self, Self::OpenRouter)
    }

    pub fn is_copilot(&self) -> bool {
        matches!(self, Self::Copilot)
    }

    pub fn is_cursor(&self) -> bool {
        matches!(self, Self::Cursor)
    }

    pub fn is_bedrock(&self) -> bool {
        matches!(self, Self::Bedrock)
    }

    pub fn is_claude_code(&self) -> bool {
        matches!(self, Self::ClaudeCode { .. })
    }

    /// Instance id of a non-default Claude Code route.
    pub fn claude_code_instance(&self) -> Option<&str> {
        match self {
            Self::ClaudeCode {
                instance: Some(instance),
            } => Some(instance.as_str()),
            _ => None,
        }
    }

    pub fn matches_openai_compatible_profile(&self, provider_id: &str) -> bool {
        self.profile_id()
            .is_some_and(|profile_id| profile_id.eq_ignore_ascii_case(provider_id))
    }

    pub fn is_anthropic_credential_route(&self) -> bool {
        matches!(self, Self::ClaudeOAuth | Self::AnthropicApiKey)
    }

    pub fn is_openai_credential_route(&self) -> bool {
        matches!(self, Self::OpenAIOAuth | Self::OpenAIApiKey)
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::JcodeSubscription => "subscription".to_string(),
            Self::ClaudeOAuth | Self::OpenAIOAuth | Self::CodeAssistOAuth => "oauth".to_string(),
            Self::AnthropicApiKey
            | Self::OpenAIApiKey
            | Self::GeminiApiKey
            | Self::OpenAiCompatible { .. } => "api key".to_string(),
            Self::OpenRouter => "openrouter".to_string(),
            Self::Copilot => "copilot".to_string(),
            Self::Cursor => "cursor".to_string(),
            Self::Bedrock => "bedrock".to_string(),
            Self::Antigravity => "https".to_string(),
            Self::RemoteCatalog => "remote-catalog".to_string(),
            Self::Current => "current".to_string(),
            Self::GrokBuild => "grok-build-acp".to_string(),
            Self::ClaudeCode { .. } => "claude-code".to_string(),
            Self::Other(method) => method
                .split_once(':')
                .map(|(method, _)| method)
                .unwrap_or(method)
                .to_string(),
        }
    }
}
