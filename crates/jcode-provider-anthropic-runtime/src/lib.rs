// Purpose: Hold Anthropic session state, transport overrides, canonical input fingerprints and stream accumulators.
// Invariants: Keep OAuth and direct endpoints distinct and exclude credentials from canonical input.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/canonical_input_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/late_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/native_web_search.rs
// ├── crates/jcode-provider-anthropic-runtime/src/native_web_search_sse_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_preflight.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_event_processing.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_types.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_utf8_chunk_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_limit_reset_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: async_trait [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio_stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts/api_routes.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests/wire.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/attachments.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/cache.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/models.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/reasoning_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/repairs.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/stream.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests_additional_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/canonical_input_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/late_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/native_web_search_sse_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_preflight.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_event_processing.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
// ├── crates/jcode-provider-anthropic-runtime/tests/tenant_wire.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-schema-dialect/tests/recovery_coverage.rs
// └── src/cli/startup/provider_runtimes.rs
//! Direct Anthropic Messages API provider runtime (OAuth subscription + API
//! key, SSE streaming, service tiers, reasoning efforts), moved out of
//! `jcode-base` so provider edits compile only this crate plus a binary
//! relink instead of rebuilding the base -> app-core -> tui spine. The
//! binary's composition root registers [`AnthropicProvider`] with
//! `jcode_base::provider::external` at startup.
//!
//! Pure header/attribution helpers that base's usage/sidecar code needs
//! (`apply_oauth_attribution_headers`, `CLAUDE_CLI_USER_AGENT`, API-key
//! loading, cache-TTL toggles) stay in `jcode_base::provider::anthropic`;
//! this crate re-uses them from there.

//! Direct Anthropic API provider
//!
//! Uses the Anthropic Messages API directly without the Python SDK.
//! This provides better control and eliminates the Python dependency.
#![deny(unsafe_code)]

mod credentials;
mod effort;
mod instance;
mod messages;
mod oauth_preflight;
mod provider;
mod transport;

#[cfg(test)]
use messages::add_message_cache_breakpoint;
#[cfg(test)]
use messages::{build_system_param_split, format_messages_with_identity};
use transport::UsageLimitExhausted;
#[cfg(test)]
use transport::{anthropic_status_error, parse_sse_event, stream_response, tag_usage_limit_reset};

#[cfg(test)]
mod tenant_tests;

mod reasoning_request;
mod request_repair;
mod tenant;
mod usage_recording;
use usage_recording::format_reset_duration;

#[cfg(test)]
mod tenant_native_tests;

mod catalog;

use jcode_base::auth;
use jcode_base::auth::oauth;
use jcode_provider_core::{AccountPin, AccountPinSlot, AccountProviderKind, AccountScope};
use jcode_provider_core::{EventStream, NativeToolResultSender, Provider};
fn oauth_beta_headers(model: &str) -> &'static str {
    jcode_provider_core::anthropic_oauth_beta_headers(model)
}

use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::StreamExt;
use jcode_base::provider::anthropic::{
    AVAILABLE_MODELS, AnthropicCredentialMode, CLAUDE_CLI_USER_AGENT,
    apply_oauth_attribution_headers, is_cache_ttl_1h, load_anthropic_api_key,
};
#[cfg(test)]
use jcode_base::provider::anthropic::{OAUTH_BETA_HEADERS, effectively_1m};
#[cfg(test)]
use jcode_message_types::{ContentBlock, Role};
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
#[cfg(test)]
use jcode_provider_anthropic::{
    ApiContentBlock, ApiSystem, ApiThinking, ToolResultContent, ToolResultContentBlock,
};
use jcode_provider_anthropic::{ApiMessage, ApiMetadata, ApiRequest, ApiTool};
use jcode_provider_core::{
    anthropic_is_1m_model as is_1m_model,
    anthropic_map_tool_name_from_oauth as map_tool_name_from_oauth,
    anthropic_strip_1m_suffix as strip_1m_suffix,
};
use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tokio::sync::{RwLock, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

/// Anthropic Messages API endpoint
const API_URL: &str = "https://api.anthropic.com/v1/messages";

/// OAuth endpoint (with beta=true query param)
const API_URL_OAUTH: &str = "https://api.anthropic.com/v1/messages?beta=true";

#[cfg(test)]
static OAUTH_API_URL_OVERRIDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn oauth_api_url() -> String {
    #[cfg(test)]
    if let Some(url) = OAUTH_API_URL_OVERRIDE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    {
        return url;
    }
    API_URL_OAUTH.to_string()
}

fn direct_api_url() -> String {
    let base = jcode_env::var("JCODE_ANTHROPIC_API_BASE")
        .ok()
        .or_else(|| jcode_env::var("ANTHROPIC_BASE_URL").ok())
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty());
    match base {
        Some(base) if base.ends_with("/messages") => base,
        Some(base) => format!("{base}/messages"),
        None => API_URL.to_string(),
    }
}

fn configured_direct_headers() -> Result<HeaderMap> {
    let Some(raw) = jcode_env::var("JCODE_ANTHROPIC_HEADERS")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(HeaderMap::new());
    };
    let headers: std::collections::BTreeMap<String, String> = serde_json::from_str(&raw)
        .context("JCODE_ANTHROPIC_HEADERS must be a JSON object of string values")?;
    let mut result = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .with_context(|| format!("invalid Anthropic-compatible header name '{name}'"))?;
        let value = HeaderValue::from_str(&value)
            .with_context(|| format!("invalid value for Anthropic-compatible header '{name}'"))?;
        result.insert(name, value);
    }
    Ok(result)
}

fn direct_auth_mode() -> String {
    jcode_env::var("JCODE_ANTHROPIC_AUTH")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            if jcode_env::var("ANTHROPIC_AUTH_TOKEN")
                .ok()
                .is_some_and(|value| !value.trim().is_empty())
            {
                "bearer".to_string()
            } else {
                "header".to_string()
            }
        })
        .trim()
        .to_ascii_lowercase()
}

#[derive(Clone)]
struct DirectTransportConfig {
    api_url: String,
    oauth_api_url: Option<String>,
    tenant: bool,
    /// An explicit set_model pins even a previously automatic tenant route.
    tenant_model_fallback: Arc<AtomicBool>,
    headers: std::result::Result<HeaderMap, String>,
    auth_mode: String,
    auth_header: String,
}

impl DirectTransportConfig {
    fn from_env() -> Self {
        Self {
            api_url: direct_api_url(),
            oauth_api_url: None,
            tenant: false,
            tenant_model_fallback: Arc::default(),
            headers: configured_direct_headers().map_err(|err| format!("{err:#}")),
            auth_mode: direct_auth_mode(),
            auth_header: jcode_env::var("JCODE_ANTHROPIC_AUTH_HEADER")
                .unwrap_or_else(|_| "x-api-key".to_string()),
        }
    }
}

fn active_anthropic_profile_models() -> Option<Vec<String>> {
    let Ok(profile_name) = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE") else {
        return None;
    };
    let profile = jcode_base::config::config().providers.get(&profile_name)?;
    if !matches!(
        profile.provider_type,
        jcode_base::config::NamedProviderType::AnthropicCompatible
    ) {
        return None;
    }
    let mut models = profile
        .models
        .iter()
        .map(|configured| configured.id.clone())
        .collect::<Vec<_>>();
    if let Some(default) = &profile.default_model
        && !models.contains(default)
    {
        models.push(default.clone());
    }
    Some(models)
}

#[cfg(test)]
pub(crate) const OAUTH_BETA_HEADERS_1M: &str = jcode_provider_core::ANTHROPIC_OAUTH_BETA_HEADERS_1M;

/// Cached OAuth credentials
#[derive(Clone)]
struct CachedCredentials {
    access_token: String,
    refresh_token: String,
    expires_at: i64,
    /// Access/refresh token pair of the stored credential this cache entry
    /// was derived from. The cache is only reused while the stored credential
    /// still matches, so a relogin, account switch, or external Claude Code
    /// login is picked up by every live session on its next request.
    source: (String, String),
}

/// Direct Anthropic API provider
pub struct AnthropicProvider {
    tenant: Option<jcode_base::provider::external::TenantNativeProviderSpec>,
    client: Client,
    model: Arc<std::sync::RwLock<String>>,
    reasoning_effort: Arc<std::sync::RwLock<Option<String>>>,
    service_tier: Arc<std::sync::RwLock<Option<String>>>,
    /// Cached OAuth credentials (None if using API key)
    credentials: Arc<RwLock<Option<CachedCredentials>>>,
    /// Per-session account pin. Read on every credential resolution
    /// (including inside the spawned stream task and its retry waits) so a
    /// pin change takes effect on the next request or retry.
    account_pin: AccountPinSlot,
    credential_mode: Arc<RwLock<AnthropicCredentialMode>>,
    /// Actual credential resolved for this runtime's latest request: unknown,
    /// OAuth, or API key. Auto may fall back after a failed OAuth refresh.
    request_credential: Arc<AtomicU8>,
    /// Explicit `JCODE_ANTHROPIC_MAX_TOKENS` override. When unset, the output
    /// budget is derived per model so newer generations are not clamped to the
    /// legacy 32K default.
    max_tokens_override: Option<u32>,
    oauth_session_id: String,
    oauth_preflight_done: Arc<AtomicBool>,
    direct_transport: DirectTransportConfig,
    /// Named profiles pin their credential at runtime construction so another
    /// session/profile cannot redirect this runtime to a different process env.
    profile_api_key: Option<std::result::Result<String, String>>,
    /// Follows a renewed key of that profile, at the same address only.
    profile_login: Option<jcode_base::provider_catalog::ProfileLogin>,
    profile_models: Option<Vec<String>>,
    profile_name: Option<String>,
}

fn log_anthropic_canonical_input(
    model: &str,
    format: &str,
    request: &ApiRequest,
    is_oauth: bool,
    split_prompt: bool,
) {
    let payload = anthropic_canonical_payload(request);
    let message_items = payload["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let system_value = payload.get("system").filter(|value| !value.is_null());
    let tools_value = payload.get("tools").filter(|value| !value.is_null());

    jcode_provider_core::fingerprint::log_provider_canonical_input(
        "anthropic",
        model,
        format,
        &payload,
        message_items,
        system_value,
        tools_value,
        request.tools.as_ref().map(|tools| tools.len()),
        &[
            ("oauth", is_oauth.to_string()),
            ("split_prompt", split_prompt.to_string()),
        ],
    );
}

fn anthropic_canonical_payload(request: &ApiRequest) -> Value {
    let messages_value = serde_json::to_value(&request.messages).unwrap_or(Value::Null);
    let system_value = request
        .system
        .as_ref()
        .and_then(|system| serde_json::to_value(system).ok());
    let tools_value = request
        .tools
        .as_ref()
        .and_then(|tools| serde_json::to_value(tools).ok());
    let mut payload = json!({
        "model": &request.model,
        "max_tokens": request.max_tokens,
        "thinking": &request.thinking,
        "output_config": &request.output_config,
        "temperature": request.temperature,
    });

    let Value::Object(object) = &mut payload else {
        return Value::Null;
    };
    object.insert("messages".into(), messages_value);
    object.insert("system".into(), system_value.unwrap_or(Value::Null));
    object.insert("tools".into(), tools_value.unwrap_or(Value::Null));
    payload
}

#[cfg(test)]
mod canonical_input_tests;

#[path = "lib_stream_retries.rs"]
mod stream_retries;
use stream_retries::*;

#[path = "oauth_credentials.rs"]
mod oauth_credentials;
use oauth_credentials::*;

mod error_classification;
use error_classification::*;

/// Accumulator for tool_use blocks (input comes in chunks)
struct ToolUseAccumulator {
    input_json: String,
}

/// SSE event from the stream
struct SseEvent {
    event_type: String,
    data: String,
}

/// Mutable accumulator state threaded through [`process_sse_event`] across a
/// single SSE response stream.
#[derive(Default)]
struct SseStreamState {
    current_tool_use: Option<ToolUseAccumulator>,
    /// Server tool block (`server_tool_use`) being streamed. Its input arrives
    /// as `input_json_delta` like a client tool, but the provider runs it, so it
    /// is emitted as a provider-native item instead of a jcode tool call.
    current_server_block: Option<native_web_search::ServerBlockAccumulator>,
    current_thinking_block: bool,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    served_model: Option<String>,
    service_tier: Option<String>,
    speed: Option<String>,
    cache_creation_5m: Option<u64>,
    cache_creation_1h: Option<u64>,
    /// Lowercased base id of the model we asked for, so `message_start` can flag
    /// a silent server-side substitution (e.g. an unavailable id aliased to a
    /// different model). Empty when unknown (e.g. in unit tests).
    requested_model_base: String,
    /// Set once we have warned about a substitution, so we only warn per stream.
    warned_model_substitution: bool,
}

#[path = "sse_event_processing.rs"]
mod sse_event_processing;
use sse_event_processing::process_sse_event;

mod sse_types;
use sse_types::{
    ApiContentBlockStart, ApiDelta, ContentBlockDeltaEvent, ContentBlockStartEvent,
    MessageDeltaEvent, MessageStartEvent,
};

mod context_window;
mod native_web_search;
#[cfg(test)]
mod native_web_search_sse_tests;

#[cfg(test)]
#[allow(clippy::await_holding_lock)]
#[path = "anthropic_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "usage_limit_reset_tests.rs"]
mod usage_limit_reset_tests;

#[cfg(test)]
#[path = "late_tool_result_tests.rs"]
mod late_tool_result_tests;

#[cfg(test)]
mod account_failover_tests;

#[cfg(test)]
mod account_binding_tests;

#[cfg(test)]
mod sse_utf8_chunk_tests;
