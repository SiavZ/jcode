// Purpose: Define provider and persistent socket state and expose the native and tenant providers.
// Invariants: Keep the credential cache and continuation slot on each provider. A closed receiver cannot interrupt cleanup of a transport attempt.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/native_web_search.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_owned_request_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_retry_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/persistent_reasoning.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_failure.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/video.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-stream [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/protocol.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_owned_request_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cache_affinity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/overload_retry.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix_fixture.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_terminal.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/request_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_identity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/transport_activity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/transport_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_cancel_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs
// ├── crates/jcode-provider-openai-runtime/tests/tenant_wire.rs
// └── src/cli/startup/provider_runtimes.rs
//! Purpose: execute native OpenAI requests with endpoint-scoped catalog validation.
//! Inbound: provider model selection, refresh, and account binding operations.
//! Outbound: Responses transport, credential storage, and scoped catalog services.
//!
#![cfg_attr(not(test), deny(unsafe_code))]
//! OpenAI provider runtime (Codex OAuth + API key, Responses API over SSE and
//! persistent WebSocket), moved out of `jcode-base` so provider edits compile
//! only this crate plus a binary relink instead of rebuilding the
//! base -> app-core -> tui spine. The binary's composition root registers
//! [`OpenAIProvider`] with `jcode_base::provider::external` at startup.
//!
//! Model-catalog/account-availability state stays in `jcode_base::provider`
//! (it is shared vocabulary for routing), as does the pure request shaping in
//! `jcode_base::provider::openai_request`.
// Tests hold the std env/home serialization lock across awaits on purpose.
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::{FutureExt, SinkExt, StreamExt as FuturesStreamExt};
use jcode_base::auth::codex::CodexCredentials;
use jcode_base::auth::oauth;
use jcode_base::provider::openai_request::{
    build_responses_input, build_tools, insert_additional_tools,
};
#[cfg(test)]
use jcode_message_types::TOOL_OUTPUT_MISSING_TEXT;
use jcode_message_types::{Message as ChatMessage, StreamEvent, ToolDefinition};
use jcode_provider_core::{AccountPin, AccountPinSlot, AccountProviderKind};
use jcode_provider_core::{EventStream, Provider};

#[cfg(test)]
const OPENAI_API_BASE: &str = "https://api.openai.com/v1";
use reqwest::header::HeaderValue;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, LazyLock, RwLock as StdRwLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

mod model_selection;
mod openai_ws_connect;
mod persistent_reasoning;
mod response_endpoints;
mod response_request;
mod transport_scope;
#[cfg(test)]
mod transport_scope_tests;
mod video;
use openai_ws_connect::connect_ws;
mod native_compaction;
mod openai_retry_diagnostics;
mod openai_stream_cancellation;
mod openai_stream_diagnostics;

const CHATGPT_API_BASE: &str = "https://chatgpt.com/backend-api/codex";
const RESPONSES_PATH: &str = "responses";
const DEFAULT_MODEL: &str = jcode_provider_core::DEFAULT_OPENAI_MODEL;
/// `originator` header for ChatGPT-login (Codex backend) requests.
///
/// This used to be `codex_cli_rs` to look like the official Codex CLI. Live
/// probes on 2026-11-05 against chatgpt.com/backend-api/codex (HTTPS and
/// websocket, two ChatGPT accounts, gpt-5.6-sol and gpt-6-astra) showed
/// `codex_cli_rs`, `jcode` and no originator at all are all accepted and get
/// identical `x-codex-plan-type` / `x-codex-active-limit` / usage headers, so
/// Jcode now identifies itself. See
/// docs/ANTHROPIC_OAUTH_IDENTITY_PROBE_2026_11_05.md.
const ORIGINATOR: &str = "jcode";

pub(crate) const CHATGPT_WEB_MODEL: &str = jcode_provider_core::CHATGPT_WEB_MODEL;

use model_capabilities::{
    is_chatgpt_web_model, model_supports_additional_tools, model_supports_image_generation,
};
mod model_capabilities;

use jcode_provider_core::transport::{MAX_ATTEMPTS as MAX_RETRIES, RETRY_BASE_DELAY_MS};

const WEBSOCKET_UPGRADE_REQUIRED_ERROR: StatusCode = StatusCode::UPGRADE_REQUIRED;
const WEBSOCKET_CONNECT_TIMEOUT_SECS: u64 = 8;
/// Maximum age of a persistent WebSocket connection before forcing reconnect
const WEBSOCKET_PERSISTENT_MAX_AGE_SECS: u64 = 3000; // 50 min (server limit is 60 min)
const WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS: u64 = 1500;
const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 32_768;
static WEBSOCKET_COOLDOWNS: LazyLock<Arc<RwLock<HashMap<String, Instant>>>> =
    LazyLock::new(|| Arc::new(RwLock::new(HashMap::new())));
static WEBSOCKET_FAILURE_STREAKS: LazyLock<Arc<RwLock<HashMap<String, u32>>>> =
    LazyLock::new(|| Arc::new(RwLock::new(HashMap::new())));

mod request_modes;
use request_modes::{OpenAINativeCompactionMode, OpenAITransport, OpenAITransportMode};

mod stream_failure;
use stream_failure::OpenAIStreamFailure;

/// Shared dual-auth credential pin (see `jcode_provider_core::CredentialMode`).
/// The OpenAI-specific alias is kept so existing call sites read naturally.
pub(crate) use jcode_provider_core::CredentialMode as OpenAICredentialMode;

mod stream_status;
use stream_status::{log_openai_stream_lifecycle, openai_request_model};

/// Persistent WebSocket connection state for incremental continuation.
/// Keeps the connection alive across turns so we can use `previous_response_id`
/// to send only new items instead of the full conversation each turn.
struct PersistentWsState {
    ws_stream: openai_ws_connect::OpenAIWs,
    /// Actual handshake identity. Never logged. Forks can update shared
    /// credentials without directly clearing this provider's private socket.
    identity: (String, Option<String>, String, Option<String>),
    /// Cache affinity used by the handshake. A session rebind must reconnect.
    cache_key: Option<String>,
    last_response_id: String,
    connected_at: Instant,
    last_activity_at: Instant,
    /// Last completed model response. Unlike `last_activity_at`, background
    /// ping/pong traffic does not advance this, so the configured idle lifetime
    /// still bounds how long an unused session retains a socket.
    last_response_completed_at: Instant,
    /// Number of messages sent in this conversation chain
    message_count: usize,
    /// Number of items we sent in the last full request (for detecting conversation changes)
    last_input_item_count: usize,
    /// Fingerprints of the last canonical full input. A larger input can still
    /// rewrite earlier items (for example, when tool outputs are reordered).
    /// A count alone is not a safe continuation cursor in that case.
    last_input_item_hashes: Vec<u64>,
    /// Actual output of the previous response, used to remove only server-owned replay.
    last_response_output: Vec<Value>,
}

mod ws_input;
use ws_input::*;

mod ws_idle_policy;
#[cfg(test)]
use ws_idle_policy::idle_requires_reconnect_with;
use ws_idle_policy::{persistent_ws_idle_needs_healthcheck, persistent_ws_idle_requires_reconnect};

mod account_binding;
mod model_options;
mod provider_setup;
mod ws_keepalive;
use account_binding::load_credentials_for_mode;
#[cfg(test)]
use ws_idle_policy::{
    WEBSOCKET_PERSISTENT_HEALTHCHECK_IDLE_SECS, WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT,
};

#[cfg(test)]
use ws_keepalive::spawn_persistent_ws_keepalive_with_interval;
use ws_keepalive::{
    PersistentWsHealth, ensure_persistent_ws_is_healthy, spawn_persistent_ws_keepalive,
};

fn configured_value(key: &str) -> Option<String> {
    jcode_env::var(key).ok()
}

// Closed output means the caller left. Cleanup still has to finish.
async fn send_best_effort(tx: &mpsc::Sender<Result<StreamEvent>>, event: Result<StreamEvent>) {
    drop(tx.send(event).await);
}

async fn emit_connection_phase(
    tx: &mpsc::Sender<Result<StreamEvent>>,
    phase: jcode_message_types::ConnectionPhase,
) {
    send_best_effort(tx, Ok(StreamEvent::ConnectionPhase { phase })).await;
}

async fn emit_status_detail(tx: &mpsc::Sender<Result<StreamEvent>>, detail: impl Into<String>) {
    send_best_effort(
        tx,
        Ok(StreamEvent::StatusDetail {
            detail: detail.into(),
        }),
    )
    .await;
}

fn format_status_duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 3600 {
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        format!("{}h {}m", hours, mins)
    } else if secs >= 60 {
        let mins = secs / 60;
        let rem_secs = secs % 60;
        format!("{}m {}s", mins, rem_secs)
    } else {
        format!("{}s", secs)
    }
}

pub struct OpenAIProvider {
    client: Client,
    api_base: String,
    credentials: Arc<RwLock<CodexCredentials>>,
    /// Per-session account pin, read on every credential resolution
    /// (including the spawned stream task and its retries).
    account_pin: AccountPinSlot,
    credential_mode: Arc<RwLock<OpenAICredentialMode>>,
    model: Arc<RwLock<String>>,
    prompt_cache_key: Option<String>,
    cache_session_id: StdRwLock<String>,
    prompt_cache_retention: Option<String>,
    max_output_tokens: Option<u32>,
    reasoning_effort: Arc<StdRwLock<Option<String>>>,
    model_reasoning_efforts: Arc<StdRwLock<HashMap<String, Vec<String>>>>,
    model_service_tiers: Arc<StdRwLock<HashMap<String, Vec<String>>>>,
    service_tier: Arc<StdRwLock<Option<String>>>,
    native_compaction_mode: OpenAINativeCompactionMode,
    native_compaction_threshold_tokens: usize,
    transport_mode: Arc<RwLock<OpenAITransportMode>>,
    websocket_cooldowns: Arc<RwLock<HashMap<String, Instant>>>,
    websocket_failure_streaks: Arc<RwLock<HashMap<String, u32>>>,
    /// Persistent WebSocket connection for incremental continuation
    persistent_ws: Arc<Mutex<Option<PersistentWsState>>>,
    prewarm: Arc<openai_websocket_prewarm::PrewarmSlot>,
    /// Browser-backed ChatGPT state for web-only models such as GPT-5.6 Pro.
    chatgpt_web: Arc<chatgpt_web::ChatGptWebState>,
    /// True when this runtime was created without API credentials. It can still
    /// serve browser-backed models and upgrades in place after a successful login.
    browser_only: Arc<AtomicBool>,
    browser_model_unset: AtomicBool,
}

impl OpenAIProvider {
    /// Resolve the OpenAI Responses API base URL for **API-key** mode.
    ///
    /// Defaults to `https://api.openai.com/v1`, but honors a user override so
    /// the native `openai-api` provider can target a local/proxied Responses
    /// API endpoint (issue #343). Checked in order:
    /// `JCODE_OPENAI_API_BASE`, `OPENAI_BASE_URL`, `OPENAI_API_BASE`.
    ///
    /// The override must be an absolute `http(s)://` URL; anything else is
    /// logged and ignored so a malformed value never silently breaks requests.
    /// A `/responses` suffix is not expected here (it is appended by callers),
    /// so a trailing `/responses` is trimmed to avoid `.../responses/responses`.
    pub(crate) fn resolve_api_base() -> String {
        jcode_base::provider::openai::resolve_api_base()
    }

    fn is_browser_only(&self) -> bool {
        self.browser_only.load(AtomicOrdering::Acquire)
    }

    fn is_chatgpt_mode(credentials: &CodexCredentials) -> bool {
        !credentials.refresh_token.is_empty() || credentials.id_token.is_some()
    }

    fn should_prefer_websocket(model: &str) -> bool {
        !model.trim().is_empty()
    }

    fn current_model(&self) -> String {
        // Use try_read to avoid blocking - fall back to default if locked
        self.model
            .try_read()
            .map(|m| m.clone())
            .unwrap_or_else(|_| DEFAULT_MODEL.to_string())
    }

    fn pinned_account_label(&self) -> Option<String> {
        self.account_pin.get().map(|pin| pin.label)
    }
}

#[path = "openai/stream.rs"]
mod stream;

use self::openai_stream_runtime::{
    PersistentWsResult, is_retryable_error_with_hint, openai_access_token,
};
#[cfg(test)]
use self::openai_stream_runtime::{is_retryable_error, try_persistent_ws_continuation};

#[cfg(test)]
use self::stream::handle_openai_output_item;
use self::stream::{OpenAIResponsesStream, parse_openai_response_event};

mod chatgpt_web;
mod native_web_search;
mod openai_prewarm_request;
mod openai_provider_impl;
mod openai_stream_runtime;
mod openai_websocket_prewarm;

#[path = "openai/websocket_health.rs"]
mod websocket_health;

use self::websocket_health::{
    WEBSOCKET_FALLBACK_NOTICE, WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS,
    classify_websocket_fallback_reason, is_stream_activity_event, record_websocket_fallback,
    record_websocket_success, summarize_websocket_fallback_reason, websocket_activity_timeout_kind,
    websocket_cooldown_remaining, websocket_next_activity_timeout_secs_with_completion,
};
#[cfg(test)]
use self::websocket_health::{
    WEBSOCKET_MODEL_COOLDOWN_BASE_SECS, WEBSOCKET_MODEL_COOLDOWN_MAX_SECS, WebsocketFallbackReason,
    clear_websocket_cooldown, is_websocket_activity_payload, is_websocket_first_activity_payload,
    normalize_transport_model, set_websocket_cooldown, websocket_cooldown_for_streak,
    websocket_next_activity_timeout_secs, websocket_remaining_timeout_secs,
};

#[cfg(test)]
#[path = "openai_owned_request_tests.rs"]
mod owned_request_tests;

#[cfg(test)]
#[path = "openai_tests.rs"]
mod tests;

#[cfg(test)]
mod account_binding_tests;

mod tenant;
pub use tenant::TenantOpenAIProvider;

#[cfg(test)]
mod tenant_native_tests;
