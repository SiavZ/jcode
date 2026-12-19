// Purpose: Represent connection phases, tool and reasoning deltas, usage, wake signals and final text corrections.
// Invariants: Accept only complete wake tokens with an optional single tag. Replace only a nonempty exact suffix and return its byte offset.
// Outbound module/file tree:
// crates/jcode-message-types/src/stream.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib_tests.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-protocol/src/protocol_tests/misc_events.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct InputShellResult {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub failed_to_start: bool,
}

/// Connection phase for status bar transparency.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ConnectionPhase {
    /// Refreshing OAuth token
    Authenticating,
    /// TCP + TLS / websocket transport setup to the API
    Connecting,
    /// Uploading the request (context) and waiting for response headers
    SendingRequest,
    /// Request accepted, waiting for the model's first output byte
    WaitingForResponse,
    /// First byte received, stream is active
    Streaming,
    /// Retrying after a transient error
    Retrying { attempt: u32, max: u32 },
}

impl std::fmt::Display for ConnectionPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectionPhase::Authenticating => write!(f, "authenticating"),
            ConnectionPhase::Connecting => write!(f, "connecting"),
            ConnectionPhase::SendingRequest => write!(f, "sending request"),
            ConnectionPhase::WaitingForResponse => write!(f, "waiting for response"),
            ConnectionPhase::Streaming => write!(f, "streaming"),
            ConnectionPhase::Retrying { attempt, max } => {
                write!(f, "retrying ({}/{})", attempt, max)
            }
        }
    }
}

/// `MessageEnd` stop reason of a provider turn that deliberately has nothing
/// to say (e.g. a Claude Code wake whose output was already shown). Its empty
/// reply is final, never an upstream failure to retry.
pub const NO_REPLY_STOP_REASON: &str = "no_reply";

/// Text of the input that wakes a jcode session to show a turn Claude Code
/// started on its own. Followed by ` (wake <token>)`.
pub const PROVIDER_WAKE_MESSAGE: &str =
    "Claude Code continued on its own after a background task event.";

/// The token of `part` when it is one provider wake, alone or behind one
/// `[...]` tag such as a client's timestamp.
pub fn provider_wake_token(part: &str) -> Option<&str> {
    let part = part.trim();
    let start = part.find(PROVIDER_WAKE_MESSAGE)?;
    let prefix = part[..start].trim_end();
    let tagged =
        prefix.starts_with('[') && prefix.ends_with(']') && prefix.matches('[').count() == 1;
    if !prefix.is_empty() && !tagged {
        return None;
    }
    let token = part[start + PROVIDER_WAKE_MESSAGE.len()..]
        .strip_prefix(" (wake ")?
        .strip_suffix(')')?;
    (!token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric())).then_some(token)
}

/// Whether `text` is only provider wakes; queued ones arrive joined by blank lines.
pub fn is_provider_wake(text: &str) -> bool {
    let mut parts = text
        .split("\n\n")
        .filter(|part| !part.trim().is_empty())
        .peekable();
    parts.peek().is_some() && parts.all(|part| provider_wake_token(part).is_some())
}

/// Streaming event from provider.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum StreamEvent {
    /// Text content delta
    TextDelta(String),
    /// A queued user message was injected into a remote agent loop mid-turn.
    SoftInterruptRelayed {
        content: String,
        client_ids: Vec<String>,
    },
    /// Correct a completed message using late provider metadata. Only replace
    /// an exact trailing match, preserving earlier messages in the response.
    TextSuffixReplace { old_text: String, new_text: String },
    /// An assistant text message ended within a provider response.
    TextDone,
    /// Tool use started
    ToolUseStart { id: String, name: String },
    /// Tool input delta (JSON fragment)
    ToolInputDelta(String),
    /// Keyed JSON fragment, allowing parallel calls to stream independently.
    ToolInputDeltaFor { id: String, delta: String },
    /// Tool use complete
    ToolUseEnd,
    /// Completion of a specific parallel call.
    ToolUseEndFor { id: String },
    /// Gemini 3 thought signature for the most recent tool call. Emitted right
    /// after the matching `ToolUseStart`/`ToolUseEnd` so the agent loop can
    /// persist it on the `ToolUse` block and replay it on later turns.
    ToolUseSignature(String),
    /// Thought signature for a specific call, including interleaved calls.
    ToolUseSignatureFor { id: String, signature: String },
    /// Tool result from provider (provider already executed the tool)
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// Image generated by a provider-native image generation tool.
    GeneratedImage {
        id: String,
        path: String,
        metadata_path: Option<String>,
        output_format: String,
        revised_prompt: Option<String>,
    },
    /// Extended thinking started
    ThinkingStart,
    /// Extended thinking delta (reasoning content)
    ThinkingDelta(String),
    /// Provider signature for the current thinking block.
    ThinkingSignatureDelta(String),
    /// Native OpenAI Responses reasoning item for future-turn replay.
    OpenAIReasoning {
        id: String,
        summary: Vec<String>,
        encrypted_content: Option<String>,
        status: Option<String>,
    },
    /// Extended thinking ended
    ThinkingEnd,
    /// Extended thinking completed with duration
    ThinkingDone { duration_secs: f64 },
    /// Message complete (may have stop reason)
    MessageEnd { stop_reason: Option<String> },
    /// A transient transport fault interrupted the stream and the provider is
    /// about to retry the same request from the top. Consumers must discard
    /// any partial output accumulated for the current attempt (text, tool
    /// calls, reasoning) so the replayed stream renders cleanly instead of
    /// duplicating. Safe for jcode HTTP providers because tools only execute
    /// after the stream completes, so a partial attempt has no side effects.
    RetryRollback { attempt: u32, max: u32 },
    /// Token usage update
    TokenUsage {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        cache_read_input_tokens: Option<u64>,
        cache_creation_input_tokens: Option<u64>,
    },
    /// Active transport/connection type for this stream
    ConnectionType { connection: String },
    /// Connection phase update (for status bar transparency)
    ConnectionPhase { phase: ConnectionPhase },
    /// Provider-supplied human-readable transport detail for the status line
    StatusDetail { detail: String },
    /// Effective tier reported by the provider, never inferred from configuration.
    ServiceTier {
        tier: String,
        requested: Option<String>,
    },
    /// Error occurred
    Error {
        message: String,
        /// Seconds until rate limit resets (if this is a rate limit error)
        retry_after_secs: Option<u64>,
    },
    /// Provider session ID (for conversation resume)
    SessionId(String),
    /// Compaction occurred (context was summarized)
    Compaction {
        trigger: String,
        pre_tokens: Option<u64>,
        /// Provider-native compaction artifact, if one was emitted.
        openai_encrypted_content: Option<String>,
    },
    /// Actual model identifier reported by the upstream response. This is
    /// attribution metadata, not a request to change the selected model.
    ResolvedModel { model: String },
    /// Upstream provider info (e.g., which provider OpenRouter routed to)
    UpstreamProvider { provider: String },
    /// Native tool call from a provider bridge that needs execution by jcode
    NativeToolCall {
        request_id: String,
        tool_name: String,
        input: serde_json::Value,
    },
    /// A complete provider-native (server-side) tool item, e.g. an Anthropic
    /// `server_tool_use` or `web_search_tool_result` block. The provider has
    /// already run the tool; consumers store it verbatim as
    /// [`crate::ContentBlock::ProviderNative`] for replay and render it for display.
    ProviderNative {
        provider: String,
        item: serde_json::Value,
    },
}

/// Apply a provider's late text correction only to an exact trailing match.
/// Returns the replaced byte offset, or None for stale/mismatched snapshots.
pub fn replace_text_suffix(text: &mut String, old_text: &str, new_text: &str) -> Option<usize> {
    if old_text.is_empty() || !text.ends_with(old_text) {
        return None;
    }
    let start = text.len() - old_text.len();
    text.truncate(start);
    text.push_str(new_text);
    Some(start)
}
