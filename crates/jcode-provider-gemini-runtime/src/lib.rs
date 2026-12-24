// Purpose: Construct the Gemini provider and define authentication selection, endpoint resolution, replayable JSON encoding and retry limits.
// Invariants: Honor forced OAuth, keep cached state shared across clones and exclude onboarding and persistent quota failures from HTTP status retries.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/history_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/request_body_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini-runtime/src/wire_tests.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: bytes [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/history_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/request_body_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini-runtime/src/wire_tests.rs
// ├── src/cli/provider_init/login_bootstrap.rs
// └── src/cli/startup/provider_runtimes.rs
#![cfg_attr(not(test), deny(unsafe_code))]
//! Gemini provider runtime (Google Code Assist OAuth + official Developer API
//! key), moved out of `jcode-base` so provider edits compile only this crate
//! plus a binary relink instead of rebuilding the base -> app-core -> tui
//! spine. The binary's composition root registers [`GeminiProvider`] with
//! `jcode_base::provider::external` at startup.

mod catalog;
mod generate;
mod http;
mod interactions;
mod state;

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use jcode_base::auth::gemini as gemini_auth;
use jcode_message_types::{ConnectionPhase, Message, StreamEvent, ToolDefinition};
use jcode_provider_core::{EventStream, Provider};
use jcode_provider_gemini::stream::{
    GeminiSseEnvelope, GeminiSseParser, GeminiStreamAccumulator, GeminiStreamFinish,
    decode_sse_chunk,
};
pub use jcode_provider_gemini::{
    AVAILABLE_MODELS, CODE_ASSIST_API_VERSION, CODE_ASSIST_ENDPOINT, ClientMetadata,
    CodeAssistGenerateRequest, CodeAssistGenerateResponse, DEFAULT_MODEL, GEMINI_API_ENDPOINT,
    GEMINI_API_VERSION, GeminiCandidate, GeminiContent, GeminiFunctionCall,
    GeminiFunctionCallingConfig, GeminiFunctionDeclaration, GeminiFunctionResponse,
    GeminiGenerationConfig, GeminiPart, GeminiPromptFeedback, GeminiRuntimeState,
    GeminiThinkingConfig, GeminiThinkingRequestMode, GeminiTool, GeminiToolConfig,
    GeminiUsageMetadata, GeminiUserTier, IneligibleTier, InlineData, LoadCodeAssistRequest,
    LoadCodeAssistResponse, LongRunningOperationResponse, OnboardUserRequest, OnboardUserResponse,
    ProjectRef, USER_TIER_FREE, VertexGenerateContentRequest, VertexGenerateContentResponse,
    build_contents, build_generation_config_for_thoughts,
    build_generation_config_for_thoughts_with_mode, build_system_instruction_with_tool_guard,
    build_tools, choose_onboard_tier, client_metadata, extract_gemini_model_ids,
    google_cloud_project_from_env, ineligible_or_project_error, is_gemini_model_id,
    is_thinking_config_rejected_error, load_code_assist_request, merge_gemini_model_lists,
    retired_individual_tier_error, validate_load_code_assist_response,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{Mutex, mpsc};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize)]
struct PersistedCatalog {
    models: Vec<String>,
    fetched_at_rfc3339: String,
}

pub struct GeminiProvider {
    client: reqwest::Client,
    model: Arc<RwLock<String>>,
    state: Arc<Mutex<Option<CachedGeminiState>>>,
    fetched_models: Arc<std::sync::Mutex<std::collections::HashMap<u64, PersistedCatalog>>>,
}

/// How the Gemini provider authenticates to Google.
#[derive(Clone)]
enum GeminiAuthMode {
    /// OAuth Code Assist (cloudcode-pa, free tier). The default when no API key
    /// is configured.
    Oauth,
    /// Official Gemini Developer API key (Google AI Studio), sent as
    /// `x-goog-api-key` to `generativelanguage.googleapis.com`.
    ApiKey(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GeminiStateKey {
    api_key: bool,
    project: Option<String>,
}

#[derive(Clone)]
struct CachedGeminiState {
    key: GeminiStateKey,
    state: GeminiRuntimeState,
}

impl GeminiProvider {
    pub fn new() -> Self {
        let model = jcode_env::var("JCODE_GEMINI_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
        Self {
            client: gemini_http_client(),
            model: Arc::new(RwLock::new(model)),
            state: Arc::new(Mutex::new(None)),
            fetched_models: Default::default(),
        }
    }

    fn base_url() -> String {
        let endpoint = jcode_env::var("CODE_ASSIST_ENDPOINT")
            .unwrap_or_else(|_| CODE_ASSIST_ENDPOINT.to_string());
        let version = jcode_env::var("CODE_ASSIST_API_VERSION")
            .unwrap_or_else(|_| CODE_ASSIST_API_VERSION.to_string());
        Self::versioned_url(&endpoint, &version)
    }

    /// Base URL for the official Gemini Developer API (Google AI Studio).
    fn developer_api_base_url() -> String {
        let endpoint = jcode_env::var("GEMINI_API_ENDPOINT")
            .unwrap_or_else(|_| GEMINI_API_ENDPOINT.to_string());
        let version =
            jcode_env::var("GEMINI_API_VERSION").unwrap_or_else(|_| GEMINI_API_VERSION.to_string());
        Self::versioned_url(&endpoint, &version)
    }

    fn versioned_url(endpoint: &str, version: &str) -> String {
        let raw = format!(
            "{}/{}",
            endpoint.trim().trim_end_matches('/'),
            version.trim().trim_matches('/')
        );
        reqwest::Url::parse(&raw).map(String::from).unwrap_or(raw)
    }

    /// Resolve the active authentication mode.
    ///
    /// An official Gemini Developer API key takes precedence over OAuth Code
    /// Assist credentials: it points at `generativelanguage.googleapis.com` with
    /// the key's own (often higher) quota, while OAuth uses the free
    /// cloudcode-pa tier. Set `JCODE_GEMINI_FORCE_OAUTH=1` to pin OAuth even when
    /// a key is present.
    fn auth_mode() -> GeminiAuthMode {
        if !gemini_auth::force_oauth()
            && let Some(api_key) = gemini_auth::api_key()
        {
            return GeminiAuthMode::ApiKey(api_key);
        }
        GeminiAuthMode::Oauth
    }
}

// Serialize through Value to retain the legacy recursively sorted object order.
// Keep only replayable bytes across HTTP awaits, rather than a second JSON tree.
fn replayable_json_body(body: &impl Serialize) -> Result<bytes::Bytes> {
    let value = serde_json::to_value(body).context("Failed to serialize Gemini request body")?;
    serde_json::to_vec(&value)
        .map(bytes::Bytes::from)
        .context("Failed to serialize Gemini request body")
}

#[cfg(test)]
mod request_body_tests;

impl Default for GeminiProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[path = "lib_provider_impl.rs"]
mod provider_impl;
impl Clone for GeminiProvider {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            model: self.model.clone(),
            state: self.state.clone(),
            fetched_models: self.fetched_models.clone(),
        }
    }
}

// Dropping the request may cancel HTTP waits and backoff, but never interrupt
// a token rotation between the remote response and local persistence.
async fn code_assist_tokens() -> Result<gemini_auth::GeminiTokens> {
    jcode_base::auth::oauth::run_refresh_transaction(gemini_auth::load_or_refresh_tokens()).await
}

fn is_vpc_sc_error(err: &anyhow::Error) -> bool {
    err.to_string().contains("SECURITY_POLICY_VIOLATED")
        && jcode_provider_core::recovery::turn_stop(&format!("{err:#}")).is_none()
}

const MAX_HTTP_RETRIES: u32 = 5;

fn gemini_http_retry_delay(
    method: &str,
    status: reqwest::StatusCode,
    body: &str,
    attempt: u32,
    retry_after: Option<Duration>,
) -> Option<Duration> {
    // Onboarding mutates account state. Do not replay it automatically when a
    // server error cannot tell us whether the first request completed.
    if attempt >= MAX_HTTP_RETRIES
        || jcode_provider_core::recovery::turn_stop(body).is_some()
        || !matches!(
            method,
            "generateContent" | "streamGenerateContent" | "loadCodeAssist" | "interactions"
        )
    {
        return None;
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let lower = body.to_ascii_lowercase();
        if [
            "daily",
            "per day",
            "per_day",
            "perday",
            "billing",
            "insufficient_quota",
            "quota_exhausted",
        ]
        .iter()
        .any(|reason| lower.contains(reason))
        {
            return None;
        }
    } else if !matches!(status.as_u16(), 500 | 502 | 503 | 504) {
        return None;
    }
    Some(jcode_provider_core::retry_after::retry_delay(
        attempt,
        1500,
        retry_after,
    ))
}

fn gemini_http_client() -> reqwest::Client {
    // Code Assist (cloudcode-pa) applies the subscription quota per client
    // identity. A/B tests with the same token, project and body showed
    // `jcode/1.0 (gemini)` throttled (429 RATE_LIMIT_EXCEEDED after 1-2
    // requests) while the official Gemini CLI UA ran unlimited. Present the
    // same identity the official CLI sends.
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        "x-goog-api-client",
        reqwest::header::HeaderValue::from_static("gl-node/26.4.0"),
    );
    reqwest::Client::builder()
        .user_agent(gemini_user_agent())
        .default_headers(headers)
        .http1_only()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(120))
        .pool_max_idle_per_host(0)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .build()
        .unwrap_or_else(|_| jcode_provider_core::shared_http_client())
}

/// User-Agent matching the official Gemini CLI. Override with
/// `JCODE_GEMINI_USER_AGENT` if Google changes the accepted format.
fn gemini_user_agent() -> String {
    if let Ok(ua) = jcode_env::var("JCODE_GEMINI_USER_AGENT")
        && !ua.trim().is_empty()
    {
        return ua;
    }
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("GeminiCLI-tui/0.57.0/{DEFAULT_MODEL} ({os}; {arch}; terminal)")
}

fn is_transient_gemini_transport_error(err: &reqwest::Error) -> bool {
    // Delegate to the shared transport classifier so Gemini recognizes the
    // same transient faults as every other provider (close_notify, connection
    // reset, DNS, HTTP/2 stream errors, ...), plus reqwest's structured
    // connect/timeout flags which don't always surface in the message text.
    err.is_connect()
        || err.is_timeout()
        || jcode_provider_core::is_transient_transport_error(&err.to_string())
}

fn is_gemini_model_not_found_error(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_ascii_lowercase();
    lower.contains("http 404")
        || lower.contains("\"status\": \"not_found\"")
        || lower.contains("requested entity was not found")
}

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;

#[cfg(test)]
mod catalog_tests;

#[cfg(test)]
mod developer_api_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod wire_tests;
