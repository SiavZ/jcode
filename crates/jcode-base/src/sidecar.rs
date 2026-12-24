// Purpose: Define lightweight completion state, provider wire shapes, model defaults and retry classification.
// Invariants: Keep provider snapshots attached to clients and distinguish permanent client failures from retryable transport errors.
// Outbound module/file tree:
// crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-base/src/sidecar/response_tests.rs
// ├── crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/sidecar_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-app-core/src/agent/session_memory_extraction.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/extraction.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/memory_rerank/tests.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/sidecar_part_01_tests.rs
// ├── crates/jcode-base/src/sidecar_part_02_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── src/bin/memory_recall_bench/judge.rs
// ├── src/bin/memory_recall_bench/llm_rerank.rs
// └── src/bin/memory_recall_bench/llm_scoring.rs
//! Lightweight sidecar client for fast, cheap model calls.
//!
//! Used for memory relevance verification and other quick tasks that don't
//! need the full Agent SDK infrastructure.
//!
//! Automatically selects the best available backend:
//! - OpenAI (gpt-5.6-luna, reasoning=none) if Codex credentials are available
//! - Claude (claude-haiku-4-5-20241022) if Claude credentials are available

use anyhow::{Context, Result};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

/// Fast/cheap OpenAI model used when Codex credentials are available.
pub const SIDECAR_OPENAI_MODEL: &str = "gpt-5.6-luna";
const SIDECAR_OPENAI_REASONING: &str = "none";
const SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL: &str = "gpt-5.4";
const SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING: &str = "low";

/// Fast/cheap Claude model used when only Claude credentials are available.
const SIDECAR_CLAUDE_MODEL: &str = "claude-haiku-4-5-20251001";

/// OpenAI Responses API
const OPENAI_API_BASE: &str = "https://api.openai.com/v1";
const CHATGPT_API_BASE: &str = "https://chatgpt.com/backend-api/codex";
const OPENAI_RESPONSES_PATH: &str = "responses";
/// See `ORIGINATOR` in jcode-provider-openai-runtime: Jcode identifies itself.
const OPENAI_ORIGINATOR: &str = "jcode";

/// Claude Messages API endpoint (with beta=true for OAuth)
const CLAUDE_API_URL: &str = "https://api.anthropic.com/v1/messages?beta=true";

/// Claude Messages API endpoint for direct API-key access (no OAuth beta flag).
const CLAUDE_API_KEY_URL: &str = "https://api.anthropic.com/v1/messages";

/// Beta headers required for OAuth. No `claude-code-*` beta, see
/// `ANTHROPIC_OAUTH_BETA_HEADERS` in jcode-provider-core.
const OAUTH_BETA_HEADERS: &str = "oauth-2025-04-20";

/// Billing attribution block that Claude subscription (OAuth) requests need.
/// Anthropic strips it before the model sees it. No identity sentence is sent,
/// see `OAUTH_BILLING_HEADER` in jcode-provider-anthropic.
const CLAUDE_OAUTH_BILLING_BLOCK: &str =
    "x-anthropic-billing-header: cc_version=2.1.280; cc_entrypoint=sdk-cli; cch=33f85;";

/// Maximum tokens for sidecar responses (keep small for speed/cost)
const DEFAULT_MAX_TOKENS: u32 = 1024;

/// Whether retrying a failed sidecar request can reasonably succeed without a
/// configuration or credential change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarErrorKind {
    Transient,
    Permanent,
}

#[derive(Debug)]
struct SidecarHttpError {
    provider: &'static str,
    status: StatusCode,
    body: String,
}

impl fmt::Display for SidecarHttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} API error ({}): {}",
            self.provider, self.status, self.body
        )
    }
}

impl std::error::Error for SidecarHttpError {}

/// Classify a sidecar failure for retry policy. HTTP client/auth/request errors
/// are permanent; throttling, server failures, and transport failures are
/// transient. Unknown provider errors retain the conservative retry behavior.
pub fn classify_error(error: &anyhow::Error) -> SidecarErrorKind {
    if let Some(error) = error.downcast_ref::<SidecarHttpError>() {
        return classify_http_status(error.status);
    }
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<reqwest::Error>() {
            if let Some(status) = error.status() {
                return classify_http_status(status);
            }
            return SidecarErrorKind::Transient;
        }
    }

    // Provider-backed sidecars may not expose a typed HTTP error yet.
    let message = error.to_string().to_ascii_lowercase();
    if [
        "400",
        "401",
        "403",
        "404",
        "bad request",
        "unauthorized",
        "forbidden",
        "not_found_error",
    ]
    .iter()
    .any(|needle| message.contains(needle))
    {
        SidecarErrorKind::Permanent
    } else {
        SidecarErrorKind::Transient
    }
}

fn classify_http_status(status: StatusCode) -> SidecarErrorKind {
    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        SidecarErrorKind::Transient
    } else if status.is_client_error() {
        SidecarErrorKind::Permanent
    } else {
        SidecarErrorKind::Transient
    }
}

/// Which backend the sidecar is using
#[derive(Debug, Clone, Copy, PartialEq)]
enum SidecarBackend {
    OpenAI,
    Claude,
    /// Dispatch through the live agent provider (`crate::provider::active_provider_fork`).
    /// Used when neither OpenAI nor Claude OAuth credentials are present but the
    /// user is running on another provider (Copilot, Antigravity, Gemini,
    /// Cursor, Bedrock, OpenRouter). This is what makes the memory sidecar work
    /// on ALL providers instead of only the two with dedicated HTTP clients.
    Provider,
}

/// Lightweight client for fast sidecar calls
#[derive(Clone)]
pub struct Sidecar {
    client: reqwest::Client,
    model: String,
    max_tokens: u32,
    backend: SidecarBackend,
    /// Provider snapshot selected with the model. Keeping the fork here avoids
    /// re-resolving a mutable global provider between sidecar construction and
    /// dispatch, which can lose an OpenAI-compatible profile and fall back to
    /// the OpenRouter default model.
    provider: Option<Arc<dyn jcode_provider_core::Provider>>,
    /// Optional explicit reasoning effort override (OpenAI Responses API).
    /// When `Some`, this effort is always sent; when `None`, the default
    /// per-model behavior applies. Used by the memory benchmark to pin
    /// GPT-5.5 with no thinking.
    reasoning_override: Option<String>,
}

mod client;
mod transport;
/// The public model constant for backward compatibility in tests.
#[cfg(test)]
pub const SIDECAR_FAST_MODEL: &str = SIDECAR_OPENAI_MODEL;

#[path = "sidecar/response_helpers.rs"]
mod response_helpers;
#[cfg(test)]
#[path = "sidecar/response_tests.rs"]
mod response_tests;

enum OpenAiSidecarError {
    Api { status: StatusCode, body: String },
    Other(anyhow::Error),
}

impl OpenAiSidecarError {
    fn other(err: anyhow::Error) -> Self {
        Self::Other(err)
    }

    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::Api { status, body } => SidecarHttpError {
                provider: "OpenAI",
                status,
                body,
            }
            .into(),
            Self::Other(err) => err,
        }
    }
}

/// A memory extracted by the sidecar
#[derive(Debug, Clone)]
pub struct ExtractedMemory {
    pub category: String,
    pub content: String,
    pub trust: String,
}

#[derive(Deserialize)]
struct SseEvent {
    #[serde(rename = "type")]
    kind: String,
    delta: Option<String>,
    error: Option<serde_json::Value>,
    #[serde(default)]
    response: Option<serde_json::Value>,
}

// Claude API types

#[derive(Serialize)]
struct ClaudeMessagesRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<ClaudeApiSystem<'a>>,
    messages: Vec<ClaudeMessage<'a>>,
}

#[derive(Serialize)]
struct ClaudeMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ClaudeApiSystem<'a> {
    Blocks(Vec<ClaudeApiSystemBlock<'a>>),
}

#[derive(Serialize)]
struct ClaudeApiSystemBlock<'a> {
    #[serde(rename = "type")]
    block_type: &'static str,
    text: &'a str,
}

#[derive(Deserialize)]
struct ClaudeMessagesResponse {
    #[serde(rename = "type")]
    kind: Option<String>,
    error: Option<serde_json::Value>,
    model: Option<String>,
    content: Vec<ClaudeContentBlock>,
    // One malformed optional counter must not discard the message or its other counters.
    #[serde(default)]
    usage: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClaudeContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(other)]
    Other,
}

#[cfg(test)]
#[path = "sidecar_tests.rs"]
mod tests;
