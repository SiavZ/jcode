// Purpose: Describe named endpoints, model capabilities, auth trust, retries, compression and account failover.
// Invariants: Keep account recovery separate from cross-provider consent. Leave automatic limit resets and ChatGPT web access disabled by default.
// Outbound module/file tree:
// crates/jcode-config-types/src/provider.rs
// ├── crates/jcode-config-types/src/claude_code.rs
// ├── crates/jcode-config-types/src/update_policy.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-config-types/src/provider.rs
// ├── crates/jcode-config-types/src/exhausted_usage_failover_tests.rs
// ├── crates/jcode-config-types/src/lib.rs
// └── crates/jcode-config-types/src/reasoning_display_defaults_tests.rs
use crate::{ClaudeCodeConfig, CrossProviderFailoverMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum NamedProviderType {
    #[serde(alias = "openai-compatible", alias = "openai_compatible")]
    #[default]
    OpenAiCompatible,
    #[serde(alias = "anthropic-compatible", alias = "anthropic_compatible")]
    AnthropicCompatible,
    OpenRouter,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NamedProviderAuth {
    #[serde(alias = "Bearer", alias = "BEARER")]
    #[default]
    Bearer,
    #[serde(alias = "Header", alias = "HEADER")]
    Header,
    #[serde(alias = "None", alias = "NONE")]
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct NamedProviderModelConfig {
    pub id: String,
    /// Whether this route accepts chat-completion requests. `false` keeps
    /// generation-only models out of the chat picker while preserving their
    /// model IDs for other provider APIs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_chat: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_thinking: Option<bool>,
    /// Output modalities returned by the model (for example `text`, `image`,
    /// or `video`). This is descriptive and does not imply matching input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_endpoints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_tool_calls: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_streaming: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_structured_outputs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<usize>,
    /// Model-specific OpenAI-compatible reasoning effort values, in any order.
    /// The runtime normalizes these to Jcode's canonical effort names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
    /// Explicitly enable or disable `/effort` for this model. When omitted,
    /// the provider-level setting and built-in model-family detection apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// Reasoning effort selected when this model becomes active. This overrides
    /// `[provider].openai_reasoning_effort` for this model only.
    #[serde(
        default,
        alias = "reasoning-effort",
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort: Option<String>,
    #[serde(
        default,
        alias = "context_limit",
        alias = "context-length",
        alias = "context-window",
        alias = "context_length",
        skip_serializing_if = "Option::is_none"
    )]
    pub context_window: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NamedProviderConfig {
    #[serde(rename = "type")]
    pub provider_type: NamedProviderType,
    pub base_url: String,
    pub api: Option<String>,
    pub auth: NamedProviderAuth,
    pub auth_header: Option<String>,
    /// Extra HTTP headers sent with every request to this provider.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub env_file: Option<String>,
    pub default_model: Option<String>,
    pub requires_api_key: Option<bool>,
    #[serde(default)]
    pub provider_routing: bool,
    #[serde(default)]
    pub model_catalog: bool,
    #[serde(default)]
    pub allow_provider_pinning: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<NamedProviderModelConfig>,
    /// Extra top-level JSON fields merged into every chat/completions request
    /// body sent to this provider. Lets users inject non-standard parameters
    /// some OpenAI-compatible backends require (e.g. NVIDIA NIM DeepSeek-V4
    /// needs `chat_template_kwargs = { thinking = true, reasoning_effort = "high" }`).
    /// Must be a JSON object; keys here override jcode-generated body fields.
    #[serde(default, alias = "extra-body", skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<serde_json::Value>,
    /// Kimi partial-mode thinking prefill seed. When set, a final assistant
    /// message with `partial: true`, empty `content`, and this string in
    /// `reasoning_content` is appended to requests for Kimi-family models, so
    /// the model continues the seeded thinking instead of starting deliberation
    /// from scratch (Moonshot partial mode). Only sent when the active model is
    /// a Kimi model and the endpoint is not a strict OpenAI-schema endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_prefill: Option<String>,
    /// Optional `name` field for the partial-mode prefill message, anchoring
    /// the response voice to a character (Moonshot docs: "compelling it to
    /// output content in the voice of the specified character").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefill_name: Option<String>,
    /// Apply the profile's `thinking_prefill` to every model on this profile,
    /// not only Kimi-family models. Some gateways (GLM proxies, z.ai coding
    /// endpoints) accept the partial-mode assistant prefill for non-Kimi
    /// models too; this opts the profile in explicitly. The strict
    /// OpenAI-schema suppression still applies.
    #[serde(
        default,
        alias = "thinking-prefill-non-kimi",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub thinking_prefill_non_kimi: bool,
    /// Whether this endpoint accepts the DeepSeek-style top-level
    /// `reasoning_effort` request field (`/effort` support). When unset, jcode
    /// auto-detects it from the active model id (DeepSeek-family models
    /// support it regardless of which gateway serves them). Set `false` to
    /// suppress auto-detection for strict-schema endpoints.
    #[serde(
        default,
        alias = "supports-reasoning-effort",
        alias = "reasoning_effort",
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_reasoning_effort: Option<bool>,
    /// Disable model-name based reasoning detection for this profile. Explicit
    /// provider/model capability settings continue to work.
    #[serde(default, alias = "disable-reasoning-heuristics")]
    pub disable_reasoning_heuristics: bool,
}

impl Default for NamedProviderConfig {
    fn default() -> Self {
        Self {
            provider_type: NamedProviderType::OpenAiCompatible,
            base_url: String::new(),
            api: None,
            auth: NamedProviderAuth::Bearer,
            auth_header: None,
            headers: std::collections::BTreeMap::new(),
            api_key_env: None,
            api_key: None,
            env_file: None,
            default_model: None,
            requires_api_key: None,
            provider_routing: false,
            model_catalog: false,
            allow_provider_pinning: false,
            models: Vec::new(),
            extra_body: None,
            thinking_prefill: None,
            prefill_name: None,
            thinking_prefill_non_kimi: false,
            supports_reasoning_effort: None,
            disable_reasoning_heuristics: false,
        }
    }
}

/// Remembered trust decisions for external auth sources managed by other tools.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AuthConfig {
    /// External auth source ids that the user has approved jcode to read/use.
    pub trusted_external_sources: Vec<String>,
    /// Path-bound approvals for external auth sources managed by other tools.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_external_source_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    /// Default model to use (e.g. "claude-opus-4-8", "copilot:claude-opus-4.6")
    pub default_model: Option<String>,
    /// Default provider to use (claude|openai|copilot|openrouter)
    pub default_provider: Option<String>,
    /// Explicit OpenAI effort override. Unset selects persistent where supported, otherwise low if available.
    pub openai_reasoning_effort: Option<String>,
    /// Reasoning effort for Anthropic Messages API output_config (none|low|medium|high|xhigh; max aliases to strongest supported)
    pub anthropic_reasoning_effort: Option<String>,
    /// Request one-hour Anthropic prompt caching instead of five minutes.
    pub anthropic_cache_ttl_1h: bool,
    /// OpenAI transport mode (auto|websocket|https)
    pub openai_transport: Option<String>,
    /// OpenAI service tier override (priority|ultrafast|flex|off). Ultrafast is opt-in.
    pub openai_service_tier: Option<String>,
    /// OpenAI native compaction mode: "auto", "explicit", or "off".
    pub openai_native_compaction_mode: String,
    /// Token threshold at which OpenAI auto native compaction should trigger.
    pub openai_native_compaction_threshold_tokens: usize,
    /// Preserve provider-native reasoning/thinking items for future-turn context when supported.
    pub preserve_reasoning_context: bool,
    /// How to handle cross-provider failover when the same input would be resent elsewhere.
    pub cross_provider_failover: CrossProviderFailoverMode,
    /// Skip the cross-provider countdown for definitive exhausted usage only.
    /// Manual cross-provider failover still disables automatic switching.
    pub exhausted_usage_immediate_failover: bool,
    /// Prefer bounded same-account retries for recoverable Anthropic rate limits
    /// before rotating to another account. Long reset delays still yield.
    pub anthropic_retry_recoverable_rate_limits: bool,
    /// Whether jcode should automatically try another account on the same provider
    /// before falling back to a different provider.
    pub same_provider_account_failover: bool,
    /// After failover moved a session to another account, move it back to
    /// the preferred account at the start of a turn once that account's
    /// usage limit has reset.
    pub account_failover_return_home: bool,
    /// Automatically redeem an earned OpenAI banked reset when weekly OAuth
    /// usage is exhausted. Never purchases credits. Disabled by default.
    pub openai_auto_banked_reset: bool,
    /// Automatically redeem earned Anthropic Fable resets for exhausted weekly
    /// OAuth usage. Never purchases credits. Disabled by default.
    pub anthropic_auto_fable_reset: bool,
    /// Preserve earned resets while the account pool router has another ready route.
    /// Applies to both OpenAI and Anthropic automatic resets. Default: true.
    pub auto_reset_only_when_no_routes: bool,
    /// When set, only eligible routes with priority below this tier precede a reset.
    /// Overrides auto_reset_only_when_no_routes.
    pub auto_reset_before_priority: Option<u32>,
    /// Copilot premium request mode: "normal", "one", or "zero"
    /// "zero" means all requests are free (no premium requests consumed)
    pub copilot_premium: Option<String>,
    /// Enterprise host for Copilot OAuth, GitHub REST, and inference endpoints.
    pub copilot_enterprise_url: Option<String>,
    /// Opt-in for ChatGPT `[web]` models. While false (the default) jcode never
    /// starts the private browser, not even for background catalog refreshes,
    /// and hides `[web]` models. Toggle with `/accounts openai web on|off`.
    pub chatgpt_web_enabled: bool,
    /// Browser executable jcode runs ChatGPT `[web]` models in. Defaults to the
    /// installed Google Chrome or Chromium. Use a browser you do not browse with:
    /// on macOS a second instance of your own browser shares its app and windows.
    /// `JCODE_CHATGPT_WEB_CHROME` overrides this.
    pub chatgpt_web_browser: Option<String>,
    /// Pin the `gemini` provider to Code Assist OAuth even when a Gemini
    /// Developer API key (`gemini.env` / `GEMINI_API_KEY`) is present. Without
    /// this an API key silently wins and every turn bills per token on the
    /// key's project. `JCODE_GEMINI_FORCE_OAUTH` overrides this value.
    pub gemini_force_oauth: bool,
    /// Google Cloud project for Gemini Code Assist OAuth. Workspace accounts
    /// require one; without it every turn fails with "requires setting
    /// GOOGLE_CLOUD_PROJECT". `GOOGLE_CLOUD_PROJECT` (or its legacy `_ID`
    /// alias) overrides this value. Config values are never exported to env.
    pub gemini_project: Option<String>,
    /// When set (non-empty), /model only lists routes from these providers.
    /// Entries match provider labels ("openai", "anthropic", "copilot",
    /// "openrouter", ...), api methods ("claude-oauth",
    /// "openai-compatible:myprofile", ...), or openai-compatible profile ids
    /// ("myprofile"). The active model's routes always stay visible.
    pub model_picker_providers: Option<Vec<String>>,
    /// Providers to hide entirely, e.g. `["cursor"]`. A hidden provider is
    /// reported as not configured even when credentials exist on disk, so it
    /// never appears in the account list, `/model`, or automatic failover.
    pub hidden_providers: Vec<String>,
    /// Max seconds to wait for streaming data before timing out a request with
    /// no data received. Base budget only: high reasoning efforts scale it up
    /// automatically (see `jcode_base::provider::stream_idle_timeout_for_effort`).
    /// Default: 180. Overridable via `JCODE_STREAM_IDLE_TIMEOUT_SECS`.
    pub stream_idle_timeout_secs: u64,
    /// Maximum request attempts for transient provider errors, including the
    /// initial attempt. Default: 8. Overridable via `JCODE_MAX_RETRIES`.
    pub max_retries: u32,
    /// Maximum exponential-backoff delay between transient-error retries.
    /// Default: 30 seconds. Overridable via `JCODE_RETRY_BACKOFF_CAP_SECS`.
    pub retry_backoff_cap_secs: u64,
    /// `[provider.claude_code]`: Claude through the local Claude Code CLI.
    pub claude_code: ClaudeCodeConfig,
    /// Request-body compression policy: "auto" (compress only when the
    /// measured uplink makes it faster), "always", or "off". Applies only to
    /// endpoints verified to accept it: gzip (Anthropic, ChatGPT HTTPS), zstd
    /// (OpenAI API), and WebSocket permessage-deflate (Responses sockets).
    /// Overridable via `JCODE_REQUEST_COMPRESSION`.
    pub request_compression: String,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            default_model: None,
            default_provider: None,
            openai_reasoning_effort: None,
            anthropic_reasoning_effort: Some("low".to_string()),
            anthropic_cache_ttl_1h: true,
            openai_transport: None,
            openai_service_tier: Some("priority".to_string()),
            openai_native_compaction_mode: "auto".to_string(),
            openai_native_compaction_threshold_tokens: 200_000,
            preserve_reasoning_context: true,
            cross_provider_failover: CrossProviderFailoverMode::Countdown,
            exhausted_usage_immediate_failover: true,
            anthropic_retry_recoverable_rate_limits: true,
            same_provider_account_failover: true,
            account_failover_return_home: true,
            openai_auto_banked_reset: false,
            anthropic_auto_fable_reset: false,
            auto_reset_only_when_no_routes: true,
            auto_reset_before_priority: None,
            copilot_premium: None,
            copilot_enterprise_url: None,
            chatgpt_web_enabled: false,
            chatgpt_web_browser: None,
            gemini_force_oauth: false,
            gemini_project: None,
            model_picker_providers: None,
            hidden_providers: Vec::new(),
            stream_idle_timeout_secs: 180,
            max_retries: 8,
            retry_backoff_cap_secs: 30,
            claude_code: ClaudeCodeConfig::default(),
            request_compression: "auto".to_string(),
        }
    }
}
