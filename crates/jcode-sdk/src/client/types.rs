// Purpose: Define connection, session, turn, runtime and file operation values.
// Invariants: An omitted system prompt preserves normal assembly. Turn usage describes the latest provider call.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-sdk/src/client/turn.rs
// ├── crates/jcode-sdk/src/ssh/options.rs
// └── crates/jcode-sdk/src/structured.rs
//! Public client operation options and response types.

use super::*;

/// How a client reaches the harness.
pub struct ConnectOptions {
    /// Defaults to the resolved harness API socket path.
    pub socket_path: Option<std::path::PathBuf>,
    /// Client identity sent in the handshake, e.g. "my-app/1.0".
    pub client_name: String,
    /// How long a request waits for its reply. `None` disables the timeout.
    pub request_timeout: Option<Duration>,
    /// Start the daemon and bridge if they are not already listening.
    ///
    /// On by default: an app that only works once the user has launched two
    /// daemons by hand is indistinguishable from a broken one.
    pub ensure_runtime: bool,
    /// Desktop inline Markdown response renderer. Other clients leave false.
    pub supports_user_response: bool,
    /// Opt in only with an isolated inline HTML renderer.
    pub supports_inline_html: bool,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            socket_path: None,
            client_name: concat!("jcode-sdk-rs/", env!("CARGO_PKG_VERSION")).to_string(),
            request_timeout: Some(Duration::from_secs(30)),
            ensure_runtime: true,
            supports_user_response: false,
            supports_inline_html: false,
        }
    }
}

/// Options fixed when a session is created.
#[derive(Clone, Debug, Default)]
pub struct CreateSessionOptions {
    /// Working directory for the new session. Omit to use the runtime default.
    pub working_dir: Option<String>,
    /// Replace the entire assembled system prompt, not just its base text.
    ///
    /// This bypasses the default prompt and assembled instruction/context additions.
    /// `None` keeps normal prompt assembly. `Some(String::new())` explicitly
    /// overrides it with an empty prompt. Immutable after creation and persisted
    /// by the runtime for resume.
    pub system_prompt: Option<String>,
    /// Restrict this session to the trusted inspection tools.
    pub read_only: bool,
    /// Exact tool names permitted. Empty permits no tools.
    pub tool_allowlist: Option<Vec<String>>,
}

/// Options for a one-shot turn.
#[derive(Default)]
pub struct RunOptions {
    /// Image or video attachments as `(MIME type, standard base64)` pairs, without data URL prefixes.
    pub images: Vec<(String, String)>,
    /// Called for every event of the turn, for progress rendering.
    #[allow(clippy::type_complexity)]
    pub on_event: Option<Box<dyn Fn(&ApiEvent) + Send>>,
    /// Auto-answer permission prompts. Only meaningful when the server
    /// advertises the `permissions` capability.
    pub auto_approve: bool,
}

/// Runtime identity and protocol metadata returned by [`JcodeClient::get_runtime_info`].
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeInfo {
    pub server: String,
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
    pub healthy: bool,
    pub session_id: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    /// Reasoning effort, e.g. `high`, when the provider exposes it.
    pub reasoning_effort: Option<String>,
    /// Credential the session bills against (`oauth` or `api_key`).
    pub auth_method: Option<String>,
    /// OAuth account label the daemon's account router selected, if any.
    pub account_label: Option<String>,
    pub providers: Vec<String>,
    pub routes: Vec<ModelRouteInfo>,
}

/// Content and truncation metadata returned by [`JcodeClient::read_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContent {
    pub path: String,
    pub content: String,
    pub size: u64,
    pub truncated: bool,
}

/// Optional constraints for [`JcodeClient::search_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchTextOptions {
    /// Restrict the search to this relative path under the session root.
    pub path: Option<String>,
    /// Maximum number of matches to return.
    pub limit: Option<u32>,
}

/// Safe filesystem metadata returned by [`JcodeClient::file_status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    pub path: String,
    pub exists: bool,
    pub kind: String,
    pub size: Option<u64>,
    pub modified_ms: Option<u64>,
}

/// What one turn produced.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TurnResult {
    /// None for natural completion. Failures still return Err and are also
    /// delivered to on_event as TurnStopped before the legacy Error event.
    pub stop_reason: Option<jcode_harness_api::TurnStopReason>,
    pub stop_message: Option<String>,
    /// All assistant text in the turn, including tool narration.
    pub text: String,
    /// Last completed assistant message, or aggregate text on older bridges.
    pub final_text: String,
    /// Framed messages. Empty when connected to an older, unframed bridge.
    pub messages: Vec<AssistantTextMessage>,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    /// Usage from the latest provider call in this turn, not a sum of calls.
    pub usage: Option<Usage>,
}

/// One assistant text message, excluding interleaved reasoning.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantTextMessage {
    /// Stream-local correlator, not a persisted history message id.
    pub message_id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub output: String,
    pub error: Option<String>,
}

/// Provider-reported counters. Cache counters may be separate from input
/// (Anthropic) or a subset of it (OpenAI), so do not blindly add them together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    /// Full prompt including cache hits and writes, when normalized by the daemon.
    /// `None` means unknown. Do not add cache counters to this total.
    pub prompt_tokens: Option<u64>,
    pub cache_read_input: Option<u64>,
    pub cache_creation_input: Option<u64>,
    /// Parts of `cache_creation_input`, not additional tokens. `None` means unknown.
    pub cache_write_ttls: Option<jcode_harness_api::CacheWriteTtls>,
    /// API-equivalent estimate for this response only. `None` means unknown,
    /// not zero. With partial coverage, zero counters can be placeholders.
    pub pricing: Option<jcode_harness_api::UsagePricingStatus>,
    pub effective_budget: Option<usize>,
}
