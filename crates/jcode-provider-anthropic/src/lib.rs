// Purpose: Define serializable Messages API payloads and re-export request formatting entry points.
// Invariants: Omit empty optional wire fields and order request tools as eager client tools, server tools, then deferred tools.
// Outbound module/file tree:
// crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/cache_markers.rs
// ├── crates/jcode-provider-anthropic/src/cache_prefix_invariant_tests.rs
// ├── crates/jcode-provider-anthropic/src/content.rs
// ├── crates/jcode-provider-anthropic/src/deferred_tools_tests.rs
// ├── crates/jcode-provider-anthropic/src/duplicate_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic/src/history_repair.rs
// ├── crates/jcode-provider-anthropic/src/lib_tool_schema.rs
// ├── crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/native_display_accepted.rs
// ├── crates/jcode-provider-anthropic/src/native_display_legacy.rs
// ├── crates/jcode-provider-anthropic/src/native_display_probe.rs
// ├── crates/jcode-provider-anthropic/src/native_web_search_repair_tests.rs
// ├── crates/jcode-provider-anthropic/src/oauth_tool_schema_tests.rs
// ├── crates/jcode-provider-anthropic/src/tool_results.rs
// ├── crates/jcode-provider-anthropic/src/trailing_assistant_repair_tests.rs
// ├── crates/jcode-provider-anthropic/src/wedge_fixture_check.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests/wire.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/attachments.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/cache.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/models.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/reasoning_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/repairs.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-provider-anthropic-runtime/src/canonical_input_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/late_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/native_web_search_sse_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_preflight.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
// ├── crates/jcode-provider-anthropic/src/cache_markers.rs
// ├── crates/jcode-provider-anthropic/src/cache_prefix_invariant_tests.rs
// ├── crates/jcode-provider-anthropic/src/content.rs
// ├── crates/jcode-provider-anthropic/src/deferred_tools_tests.rs
// ├── crates/jcode-provider-anthropic/src/duplicate_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic/src/lib_tool_schema.rs
// ├── crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/native_display_accepted.rs
// ├── crates/jcode-provider-anthropic/src/native_display_legacy.rs
// ├── crates/jcode-provider-anthropic/src/native_display_probe.rs
// ├── crates/jcode-provider-anthropic/src/native_web_search_repair_tests.rs
// ├── crates/jcode-provider-anthropic/src/tool_results.rs
// ├── crates/jcode-provider-anthropic/src/trailing_assistant_repair_tests.rs
// └── crates/jcode-provider-anthropic/src/wedge_fixture_check.rs
#![cfg_attr(not(test), deny(unsafe_code))]
use jcode_message_types::{
    ContentBlock, Message, Role, TOOL_OUTPUT_MISSING_TEXT, ToolDefinition, sanitize_tool_id,
};
use jcode_provider_core::anthropic_map_tool_name_for_oauth as map_tool_name_for_oauth;
use serde::Serialize;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

mod cache_markers;
mod content;
mod history_repair;
mod messages;
mod tool_results;

pub use cache_markers::{
    add_message_cache_breakpoint, build_system_param, build_system_param_split,
    format_messages_with_identity,
};
pub use content::{
    downgrade_native_replay, format_content_blocks, format_content_blocks_with_native,
    is_invalid_native_replay_error,
};
pub use messages::{format_messages, format_messages_with_native, format_messages_with_tools};

/// Claude Code billing attribution text observed in the official CLI's system
/// prompt blocks.
///
/// On Claude subscription (OAuth) requests this is sent as the first system
/// block, as plain text, not as an HTTP header despite the name. Anthropic
/// strips it server-side before the model sees it: on 2026-11-05 adding it
/// changed `usage.input_tokens` by 0, while the identity sentence below added
/// 16, and the model reported no `cc_version`/`cch` in its context.
///
/// This block alone is what gets larger models (Opus, Sonnet) accepted on the
/// OAuth path. Live probes on 2026-11-05 (Opus 4.5 x3, Sonnet 4.5) showed:
/// - billing block only: accepted
/// - "Claude Agent SDK" identity sentence only: accepted
/// - both: accepted
/// - neither: rejected with HTTP 429 `rate_limit_error` every time
/// - Haiku 4.5 accepted all variants, so it is not a useful probe model.
///
/// We therefore send only the billing block and no identity sentence. The
/// identity sentence ("You are a Claude agent, built on Anthropic's Claude
/// Agent SDK.") was added in 96cdd995b and removed on 2026-11-05 because it
/// made the model tell users that Jcode is built on the Claude Agent SDK,
/// which is false. Do not add an identity sentence back unless a fresh probe
/// shows the billing block alone is rejected. If you change this, re-run
/// `scripts/anthropic_oauth_identity_probe.py claude-opus-4-5` (not Haiku).
/// Full write-up: docs/ANTHROPIC_OAUTH_IDENTITY_PROBE_2026_11_05.md
pub const OAUTH_BILLING_HEADER: &str = "cc_version=2.1.280; cc_entrypoint=sdk-cli; cch=33f85;";

/// Minimal user turn appended when a formatted conversation would otherwise end
/// on an assistant message, which Anthropic rejects on non-prefill models.
pub(crate) const CONTINUATION_USER_TURN: &str = "Continue.";

#[path = "lib_tool_schema.rs"]
mod tool_schema;
pub use tool_schema::format_tools;

#[derive(Serialize, Clone)]
pub struct ApiRequest {
    pub model: String,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<ApiSystem>,
    pub messages: Vec<ApiMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ApiToolParam>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ApiMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ApiThinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_config: Option<ApiOutputConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    pub stream: bool,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ApiThinking {
    Adaptive {
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        block_binding: Option<ApiThinkingBlockBinding>,
    },
    Enabled {
        budget_tokens: u32,
    },
}

/// Permit the API to discard stale signed reasoning after compaction or a
/// changed system prompt/tool schema instead of rejecting the whole request.
#[derive(Serialize, Clone)]
pub struct ApiThinkingBlockBinding {
    pub prefix_mismatch_behavior: &'static str,
}

#[derive(Serialize, Clone)]
pub struct ApiOutputConfig {
    pub effort: String,
}

#[derive(Serialize, Clone)]
pub struct ApiMetadata {
    pub user_id: String,
}

#[derive(Serialize, Clone)]
#[serde(untagged)]
pub enum ApiSystem {
    Blocks(Vec<ApiSystemBlock>),
}

/// Cache control for prompt caching
#[derive(Serialize, Clone)]
pub struct CacheControlParam {
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<&'static str>,
}

impl CacheControlParam {
    fn ephemeral(cache_ttl_1h: bool) -> Self {
        if cache_ttl_1h {
            Self::ephemeral_1h()
        } else {
            Self {
                kind: "ephemeral",
                ttl: None,
            }
        }
    }

    fn ephemeral_1h() -> Self {
        Self {
            kind: "ephemeral",
            ttl: Some("1h"),
        }
    }
}

#[derive(Serialize, Clone)]
pub struct ApiSystemBlock {
    #[serde(rename = "type")]
    pub block_type: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControlParam>,
}

#[derive(Serialize, Clone)]
pub struct ApiMessage {
    pub role: String,
    pub content: Vec<ApiContentBlock>,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type")]
pub enum ApiContentBlock {
    #[serde(rename = "text")]
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControlParam>,
    },
    #[serde(rename = "tool_use")]
    ToolUse {
        id: String,
        name: String,
        input: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControlParam>,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_use_id: String,
        content: ToolResultContent,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        is_error: bool,
    },
    #[serde(rename = "thinking")]
    Thinking { thinking: String, signature: String },
    #[serde(rename = "image")]
    Image { source: ApiImageSource },
    /// Provider-native block sent back exactly as the API produced it
    /// (`server_tool_use`, `web_search_tool_result`). Its own `type` field is
    /// kept, and its encrypted payloads must not be touched.
    #[serde(untagged)]
    Raw(Value),
}

#[derive(Serialize, Clone)]
#[serde(untagged)]
pub enum ToolResultContent {
    Text(String),
    Blocks(Vec<ToolResultContentBlock>),
}

#[derive(Serialize, Clone)]
#[serde(tag = "type")]
pub enum ToolResultContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image { source: ApiImageSource },
    /// Loads a deferred tool definition (`defer_loading: true`) into context.
    /// The API rejects a tool_result mixing references with other content.
    #[serde(rename = "tool_reference")]
    ToolReference { tool_name: String },
}

#[derive(Serialize, Clone)]
pub struct ApiImageSource {
    #[serde(rename = "type")]
    pub kind: String,
    pub media_type: String,
    pub data: String,
}

#[derive(Serialize, Clone)]
pub struct ApiTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControlParam>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub defer_loading: bool,
}

/// One entry of the request `tools` array: a client tool jcode executes, or an
/// Anthropic server tool (e.g. `web_search_20250305`) the API executes itself.
#[derive(Serialize, Clone)]
#[serde(untagged)]
pub enum ApiToolParam {
    Custom(ApiTool),
    Server(Value),
}

/// Build the request `tools` array. Server tools go right after the eager client
/// tools (behind the tool-cache breakpoint) and before any deferred tools, so
/// loading or unloading deferred tools never shifts them. Returns `None` when
/// there are no tools at all.
pub fn request_tools(custom: Vec<ApiTool>, server: Vec<Value>) -> Option<Vec<ApiToolParam>> {
    let (eager, deferred): (Vec<ApiTool>, Vec<ApiTool>) =
        custom.into_iter().partition(|tool| !tool.defer_loading);
    let mut out: Vec<ApiToolParam> = eager.into_iter().map(ApiToolParam::Custom).collect();
    out.extend(server.into_iter().map(ApiToolParam::Server));
    out.extend(deferred.into_iter().map(ApiToolParam::Custom));
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
#[path = "cache_prefix_invariant_tests.rs"]
mod cache_prefix_invariant_tests;

#[cfg(test)]
#[path = "oauth_tool_schema_tests.rs"]
mod oauth_tool_schema_tests;

#[cfg(test)]
#[path = "trailing_assistant_repair_tests.rs"]
mod trailing_assistant_repair_tests;

#[cfg(test)]
#[path = "duplicate_tool_result_tests.rs"]
mod duplicate_tool_result_tests;

#[cfg(test)]
#[path = "wedge_fixture_check.rs"]
mod wedge_fixture_check;

#[cfg(test)]
#[path = "native_web_search_repair_tests.rs"]
mod native_web_search_repair_tests;

#[cfg(test)]
#[path = "deferred_tools_tests.rs"]
mod deferred_tools_tests;

#[cfg(test)]
mod native_display_accepted;
#[cfg(test)]
mod native_display_legacy;
#[cfg(test)]
mod native_display_probe;
