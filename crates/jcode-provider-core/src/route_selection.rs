// Purpose: Map model routes to runtime keys, stable picker IDs and runnable model specifications.
// Invariants: Saved OAuth labels, named compatible profiles and Claude Code instances keep their identities. Unknown methods remain serializable tagged variants.
// Outbound module/file tree:
// crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-protocol/src/protocol_tests/misc_events.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/settings_requests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/saved_account_route_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
use crate::{ModelRoute, ModelRouteApiMethod, oauth_account_label};
use serde::{Deserialize, Serialize};

/// Exact runtime identity for a selected model route.
///
/// A runtime key identifies the concrete endpoint/auth/account slot that will
/// send requests. It is intentionally more precise than a display provider
/// label: for example, OpenRouter and NVIDIA NIM both speak an OpenAI-compatible
/// protocol, but they must have different runtime keys because they use
/// different endpoints, auth, catalogs, and routing semantics.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RuntimeKey {
    JcodeSubscription,
    ClaudeOAuth,
    AnthropicApiKey,
    OpenAIOAuth,
    OpenAIApiKey,
    OpenRouter,
    OpenAiCompatible {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
    },
    Copilot,
    Gemini,
    Cursor,
    Bedrock,
    Antigravity,
    CodeAssistOAuth,
    RemoteCatalog,
    Current,
    GrokBuild,
    /// Claude through the local Claude Code CLI. `instance` is `None` for the
    /// configured default instance (`claude-code`), else `claude-code:<id>`.
    ClaudeCode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instance: Option<String>,
    },
    /// Catch-all for unrecognized `api_method` strings.
    ///
    /// This must be a struct variant, not `Other(String)`. Serde's internally
    /// tagged representation (`tag = "kind"`) cannot serialize a newtype
    /// variant that contains a string, which made `/model` switches onto
    /// Grok Build (and any other unknown ACP method) fail with
    /// `cannot serialize tagged newtype variant RuntimeKey::Other containing a string`.
    Other {
        method: String,
    },
}

impl RuntimeKey {
    pub fn from_api_method(api_method: &ModelRouteApiMethod, provider_label: &str) -> Self {
        match api_method {
            ModelRouteApiMethod::JcodeSubscription => Self::JcodeSubscription,
            ModelRouteApiMethod::ClaudeOAuth => Self::ClaudeOAuth,
            ModelRouteApiMethod::AnthropicApiKey => Self::AnthropicApiKey,
            ModelRouteApiMethod::OpenAIOAuth => Self::OpenAIOAuth,
            ModelRouteApiMethod::OpenAIApiKey => Self::OpenAIApiKey,
            ModelRouteApiMethod::OpenRouter => Self::OpenRouter,
            ModelRouteApiMethod::OpenAiCompatible { profile_id } => Self::OpenAiCompatible {
                profile_id: profile_id.clone(),
            },
            ModelRouteApiMethod::Copilot => Self::Copilot,
            ModelRouteApiMethod::Cursor => Self::Cursor,
            ModelRouteApiMethod::Bedrock => Self::Bedrock,
            ModelRouteApiMethod::GeminiApiKey => Self::Gemini,
            ModelRouteApiMethod::CodeAssistOAuth => Self::CodeAssistOAuth,
            ModelRouteApiMethod::Antigravity => Self::Antigravity,
            ModelRouteApiMethod::RemoteCatalog => Self::RemoteCatalog,
            ModelRouteApiMethod::Current => Self::Current,
            ModelRouteApiMethod::GrokBuild => Self::GrokBuild,
            ModelRouteApiMethod::ClaudeCode { instance } => Self::ClaudeCode {
                instance: instance.clone(),
            },
            ModelRouteApiMethod::Other(method) => {
                match ModelRouteApiMethod::parse_for_provider(method, provider_label) {
                    ModelRouteApiMethod::Antigravity => Self::Antigravity,
                    _ => Self::Other {
                        method: method.clone(),
                    },
                }
            }
        }
    }

    pub fn stable_id(&self) -> String {
        match self {
            Self::JcodeSubscription => "jcode-subscription".to_string(),
            Self::ClaudeOAuth => "claude-oauth".to_string(),
            Self::AnthropicApiKey => "anthropic-api-key".to_string(),
            Self::OpenAIOAuth => "openai-oauth".to_string(),
            Self::OpenAIApiKey => "openai-api-key".to_string(),
            Self::OpenRouter => "openrouter".to_string(),
            Self::OpenAiCompatible { profile_id } => profile_id
                .as_deref()
                .map(|profile_id| format!("openai-compatible:{profile_id}"))
                .unwrap_or_else(|| "openai-compatible".to_string()),
            Self::Copilot => "copilot".to_string(),
            Self::Gemini => "gemini".to_string(),
            Self::Cursor => "cursor".to_string(),
            Self::Bedrock => "bedrock".to_string(),
            Self::Antigravity => "antigravity".to_string(),
            Self::CodeAssistOAuth => "code-assist-oauth".to_string(),
            Self::RemoteCatalog => "remote-catalog".to_string(),
            Self::Current => "current".to_string(),
            Self::GrokBuild => "grok-build".to_string(),
            Self::ClaudeCode { instance } => claude_code_api_method(instance.as_deref()),
            Self::Other { method } => method.clone(),
        }
    }
}

/// Structured model route selection.
///
/// This is the internal source of truth for picker/RPC driven model selection.
/// Human string specs such as `openai-api:gpt-5` should be parsed into this type
/// at the command boundary instead of being used as the runtime identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RouteSelection {
    pub model: String,
    pub runtime_key: RuntimeKey,
    pub api_method: String,
    pub provider_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl RouteSelection {
    pub fn from_model_route(route: &ModelRoute) -> Self {
        let api_method = route.api_method_kind();
        Self {
            model: route.model.clone(),
            runtime_key: RuntimeKey::from_api_method(&api_method, &route.provider),
            api_method: route.api_method.clone(),
            provider_label: route.provider.clone(),
            detail: route.detail.clone(),
        }
    }

    /// Exact saved OAuth account encoded in the wire API method, if pinned.
    pub fn account_label(&self) -> Option<&str> {
        oauth_account_label(&self.api_method)
    }

    /// The string model spec that applies this route selection, including any
    /// provider routing prefix/suffix (`openai-oauth:`, `claude-api:`,
    /// `openai/gpt-5@OpenAI`, `copilot:`, ...).
    ///
    /// This is the single source of truth for translating a structured
    /// [`RouteSelection`] back into the `set_model` spec string. Both the
    /// trait-default `set_route_selection` and `MultiProvider`'s override use
    /// it so the routing-prefix policy is never duplicated or allowed to
    /// drift between provider implementations.
    pub fn routed_model_spec(&self) -> String {
        let model = self.model.trim();
        if let Some(label) = self.account_label() {
            let prefix = match self.runtime_key {
                RuntimeKey::ClaudeOAuth => Some("claude-oauth"),
                RuntimeKey::OpenAIOAuth => Some("openai-oauth"),
                _ => None,
            };
            if let Some(prefix) = prefix {
                return format!("{prefix}@{label}:{model}");
            }
        }
        match &self.runtime_key {
            RuntimeKey::JcodeSubscription => model.to_string(),
            RuntimeKey::ClaudeOAuth => format!("claude-oauth:{model}"),
            RuntimeKey::AnthropicApiKey => format!("claude-api:{model}"),
            RuntimeKey::OpenAIOAuth => format!("openai-oauth:{model}"),
            RuntimeKey::OpenAIApiKey => format!("openai-api:{model}"),
            RuntimeKey::OpenAiCompatible {
                profile_id: Some(profile_id),
            } => format!("{}:{model}", profile_id.trim()),
            RuntimeKey::OpenAiCompatible { profile_id: None } => model.to_string(),
            RuntimeKey::OpenRouter => {
                let provider = self.provider_label.trim();
                let catalog_id = openrouter_catalog_model_id(model);
                if provider.is_empty()
                    || provider.eq_ignore_ascii_case("auto")
                    || model.contains('@')
                {
                    catalog_id
                } else {
                    format!("{catalog_id}@{provider}")
                }
            }
            RuntimeKey::Copilot => format!("copilot:{model}"),
            RuntimeKey::Cursor => format!("cursor:{model}"),
            RuntimeKey::Bedrock => format!("bedrock:{model}"),
            RuntimeKey::Antigravity => format!("antigravity:{model}"),
            RuntimeKey::GrokBuild => grok_build_model_spec(model),
            RuntimeKey::ClaudeCode { .. } => claude_code_model_spec(model),
            RuntimeKey::Gemini | RuntimeKey::CodeAssistOAuth => format!("gemini:{model}"),
            RuntimeKey::RemoteCatalog | RuntimeKey::Current | RuntimeKey::Other { .. } => {
                model.to_string()
            }
        }
    }
}

/// Grok Build routing spec: `grok-4.6` and `grok-build:grok-4.6` both become
/// `grok-build:grok-4.6` so `MultiProvider::set_model` dispatches to the Grok
/// Build runtime instead of treating the bare id as the active provider's model.
pub fn grok_build_model_spec(model: &str) -> String {
    let bare = model.strip_prefix("grok-build:").unwrap_or(model).trim();
    format!("grok-build:{bare}")
}

/// Claude Code routing spec: `claude-opus-4-8` and `claude-code:claude-opus-4-8`
/// both become `claude-code:claude-opus-4-8`, so `MultiProvider::set_model`
/// dispatches to the Claude Code runtime and never to native Claude.
pub fn claude_code_model_spec(model: &str) -> String {
    let bare = model.trim();
    let bare = bare.strip_prefix("claude-code:").unwrap_or(bare).trim();
    format!("claude-code:{bare}")
}

/// Route api_method for a Claude Code instance: bare `claude-code` for the
/// default instance, `claude-code:<id>` otherwise.
pub fn claude_code_api_method(instance: Option<&str>) -> String {
    match instance.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => format!("claude-code:{id}"),
        None => "claude-code".to_string(),
    }
}

/// OpenRouter catalog id for a bare model: claude models gain an `anthropic/`
/// prefix, OpenAI models an `openai/` prefix, already-qualified ids pass
/// through. Mirrors `jcode_base::provider::openrouter_catalog_model_id` but
/// lives here so [`RouteSelection::routed_model_spec`] has no upward dep.
fn openrouter_catalog_model_id(model: &str) -> String {
    let trimmed = model.trim();
    match crate::models::provider_for_model(trimmed) {
        Some("claude") => format!("anthropic/{trimmed}"),
        Some("openai") => format!("openai/{trimmed}"),
        _ => trimmed.to_string(),
    }
}

impl RouteSelection {
    /// Stable identity of a picker route, independent of changing catalog details.
    pub fn picker_choice_id(&self) -> String {
        serde_json::json!([
            &self.model,
            &self.runtime_key,
            &self.api_method,
            &self.provider_label,
        ])
        .to_string()
    }
}
