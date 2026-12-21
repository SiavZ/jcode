// Purpose: Describe stable harness replies, streaming events and machine-readable failure codes.
// Invariants: Keep the ev tag and snake case names, optional legacy fields and final Unknown catch-all visible to SDK source checks.
// Outbound module/file tree:
// crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-harness-api/src/events/payloads.rs
// ├── crates/jcode-harness-api/src/requests.rs
// ├── crates/jcode-harness-api/src/runtime_commands.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api-server/src/background_progress.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/stdio_tests.rs
// ├── crates/jcode-harness-api/examples/harness_repl.rs
// ├── crates/jcode-harness-api/src/client.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/schema_snapshot.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/sdk_parity.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/session_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── sdk/typescript/test/error-docs.test.ts
// └── sdk/typescript/test/schema-parity.test.ts
//! Server-to-client events: replies and streaming.

use serde::{Deserialize, Serialize};

mod payloads;
pub use payloads::*;

/// Curated event surface. Internally-tagged on `"ev"`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum ApiEvent {
    /// Handshake accepted. Sent in reply to `Hello`.
    HelloOk {
        version: u32,
        /// Server name and version, e.g. "jcode/0.55.1".
        server: String,
        /// Optional capability strings for additive feature discovery.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
    },
    /// Generic success acknowledgment for requests without a richer reply.
    Ok,
    /// Reply to a runtime command. Not a transcript message or model output.
    RuntimeCommandResult {
        session_id: String,
        command: crate::RuntimeCommand,
        data: serde_json::Value,
        message: String,
    },
    /// Request failed.
    Error { code: ErrorCode, message: String },
    /// Reply to `ListSessions`.
    Sessions { sessions: Vec<SessionInfo> },
    /// Reply to `CreateSession` / `AttachSession`.
    Attached { session: SessionInfo },
    /// Reply to `ForkSession`.
    SessionForked { session: SessionInfo },
    /// Reply to `GetHistory`.
    History {
        session_id: String,
        messages: Vec<HistoryMessage>,
        /// Images anchored to user prompts or tool calls in this transcript.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<RenderedImage>,
    },
    /// Reply to `Ping`.
    Pong,
    /// Reply to `ListRewindCheckpoints`.
    RewindCheckpoints {
        session_id: String,
        checkpoints: Vec<crate::RewindCheckpoint>,
    },
    /// Session history was replaced; refresh it and retain unsent prompts as drafts.
    ConversationReplaced { session_id: String },
    /// Reply after checkpoint restoration and any refreshed History event.
    RewindComplete {
        session_id: String,
        result: crate::RewindResult,
    },
    // --- Streaming events (carry session_id, not tied to a request id) ---
    /// Assistant text delta.
    TextDelta {
        session_id: String,
        text: String,
        /// Stream correlation id, not a persisted history message id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    /// Assistant message text ended. Reasoning alone is not a boundary.
    TextDone {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    /// Replace previously streamed text for this message, including rollback.
    /// An empty replacement retracts the message, even after TextDone.
    TextReplace {
        session_id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    /// Model reasoning delta (render dim/italic; safe to ignore).
    ReasoningDelta { session_id: String, text: String },
    /// Reasoning finished for the current step.
    ReasoningDone {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_secs: Option<f64>,
    },
    /// Effective tool inventory, in reply to `ListTools`.
    Tools {
        session_id: String,
        tools: Vec<crate::SessionToolDefinition>,
    },
    /// Custom tool execution requested from the owning client.
    ToolCall {
        session_id: String,
        call_id: String,
        name: String,
        input: serde_json::Value,
    },
    /// A tool name is known, even if no argument bytes have arrived yet.
    /// Parallel calls may start before earlier calls finish streaming input.
    ToolStart {
        session_id: String,
        call_id: String,
        name: String,
    },
    /// Incremental, potentially incomplete JSON. A nonempty `call_id` identifies
    /// the call independently of event interleaving. Empty IDs are legacy input
    /// for the most recently started call.
    ToolInputDelta {
        session_id: String,
        call_id: String,
        delta: String,
    },
    ToolExec {
        session_id: String,
        call_id: String,
        name: String,
    },
    /// Prefix of a large tool result. Append in order by call_id, followed by ToolDone.output.
    ToolOutputDelta {
        session_id: String,
        call_id: String,
        delta: String,
    },
    ToolDone {
        session_id: String,
        call_id: String,
        name: String,
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Images the model just received from a tool result or image generator.
    /// Clients should render these at their transcript anchor immediately.
    SidePaneImages {
        session_id: String,
        images: Vec<RenderedImage>,
    },
    /// Complete session-scoped Markdown side-panel state. Replace the previous
    /// snapshot, including when pages is empty. Sent live and during attachment
    /// hydration, possibly before `Attached`. Subscribe before attaching.
    SidePanelState {
        session_id: String,
        snapshot: crate::SidePanelSnapshot,
    },
    /// Complete set of agent-mounted applet instances for a session. Replace
    /// the previous snapshot, including when empty. Sent live and during
    /// attachment hydration, like `SidePanelState`.
    AppletState {
        session_id: String,
        snapshot: jcode_applet_types::AgentApplets,
    },
    /// Usage for the latest provider call, not cumulative session or turn totals.
    /// Input/cache accounting is provider-specific: Anthropic reports cache
    /// reads and writes separately, while OpenAI includes cache reads in input.
    TokenUsage {
        session_id: String,
        #[serde(alias = "input_tokens")]
        input: u64,
        #[serde(alias = "output_tokens")]
        output: u64,
        /// Full prompt size including cache hits and writes, normalized by the
        /// daemon. Do not infer this by adding provider-specific counters.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_read_input: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_creation_input: Option<u64>,
        /// Breakdown of `cache_creation_input`. Absent when the split is unknown.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_write_ttls: Option<CacheWriteTtls>,
        /// Replaces the previous response's estimate. Absence is unknown, not free.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pricing: Option<UsagePricingStatus>,
        /// Authoritative effective context budget, when supplied by the daemon.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective_budget: Option<usize>,
    },
    /// A session context override changed, including its resolved budget.
    ContextCapChanged {
        session_id: String,
        max_context_tokens: Option<usize>,
        effective_budget: usize,
    },
    /// The provider request that just completed missed the KV (prompt) cache:
    /// a meaningful part of the previously cached prefix had to be resent.
    /// Follows the request's `TokenUsage`. `harness_caused` misses (the
    /// harness mutated the prefix) should be rendered prominently; switches
    /// and expiry are informational.
    KvCacheMiss {
        session_id: String,
        /// Stable snake_case id, e.g. `prefix_changed`, `expired`.
        reason: String,
        harness_caused: bool,
        missed_tokens: u64,
        expected_tokens: u64,
        read_tokens: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        documented_cause: Option<String>,
        /// Ready-to-display one-line summary.
        message: String,
    },
    /// Startup discovery settled, including failures. Counts only live tools.
    McpReady {
        session_id: String,
        tool_count: usize,
        failed_servers: Vec<String>,
    },
    /// An abnormal stop, never emitted for natural completion. This precedes
    /// TurnDone (and Error for failures). Render as status, not assistant text.
    /// Transport loss alone does not establish a Crash.
    TurnStopped {
        session_id: String,
        reason: crate::TurnStopReason,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_stop_reason: Option<String>,
    },
    /// The turn finished; the agent is idle.
    TurnDone {
        session_id: String,
        /// Absent on legacy bridges. False for all abnormal stops.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        success: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_reason: Option<crate::TurnStopReason>,
        /// Soft interrupts still queued and not seen by this turn. Present only
        /// when nonzero and the bridge advertises `soft_interrupt_ids`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_soft_interrupts: Option<u32>,
    },
    /// Queued soft interrupts were delivered to the model. Everything the
    /// model writes after this event is written having seen them, and any
    /// interrupt still queued has not been seen yet.
    ///
    /// Emitted in stream order: after the last `tool_done` of the batch and
    /// before the first output of the response that sees the messages.
    SoftInterruptInjected {
        session_id: String,
        /// Delivered human input, including steers from another attachment.
        /// Absent on older bridges and for daemon-originated context. Check
        /// `client_ids`, not text equality, before settling a local preview.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        /// Ids from `soft_interrupt.client_id`, in queue order. Several queued
        /// messages are delivered as one user message. Empty when none of the
        /// delivered messages carried an id.
        #[serde(default)]
        client_ids: Vec<String>,
        /// `B` (turn would have ended), `C` (urgent, between tools), `D`
        /// (after all tools), or `turn_start` (sent while idle, so it started
        /// a new turn).
        point: String,
        /// Tools skipped by an urgent interrupt at point C.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tools_skipped: Option<u32>,
        /// `system` or `background_task` for daemon-originated injections.
        /// Absent for user messages.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_role: Option<String>,
    },
    /// Reply to `CancelSoftInterrupts` with `client_ids`.
    SoftInterruptsCancelled {
        /// Ids removed before delivery.
        cancelled: Vec<String>,
        /// Ids that were not queued: already delivered, or never queued.
        not_queued: Vec<String>,
    },
    /// Reply to `BackgroundTool`.
    BackgroundToolResult {
        /// Whether a running tool call was moved to the background.
        moved: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_name: Option<String>,
    },
    /// The daemon requests that its external operator decide when to run the
    /// session. Emitted only when external wake ownership is configured.
    WakeRequested {
        session_id: String,
        reason: String,
        notification: String,
    },
    /// A background task the agent is waiting on reported progress, or
    /// finished.
    ///
    /// The daemon already tracks percent/counts for backgrounded work (a long
    /// build, a test sweep, a swarm plan) and pushes it to its own UI, which
    /// draws a bar. Forwarding it as a typed event means any API client can
    /// draw the same bar instead of leaving the user with a spinner that says
    /// only "still working".
    BackgroundProgress {
        session_id: String,
        /// The `bg` task id, so a client can key one bar per task.
        task_id: String,
        /// Human label for the work, e.g. `bash` or `Model list refresh`.
        label: String,
        /// Completion fraction 0..=100, when the task reports one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percent: Option<f32>,
        /// One-line status, e.g. `42% · Running tests`.
        summary: String,
        /// The task ended: clients should retire its bar.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        done: bool,
    },
    /// The agent accepted a user message: it is in the session's queue and
    /// will be processed. Sent once per `SendMessage` that the daemon acks.
    ///
    /// Distinct from the request-level `Ok`: `Ok` only says the bridge parsed
    /// the frame, while this says the agent itself has the message. A client
    /// that shows "sent" versus "acknowledged" needs the second fact, and
    /// without it the only proof a message landed is the reply, which can be
    /// minutes away.
    MessageAccepted { session_id: String },

    /// A prompt that started a turn from another client attached to this
    /// session. The daemon excludes the sender, which gets `MessageAccepted`
    /// instead. Display this as user input, not assistant output.
    PeerUserMessage { session_id: String, content: String },

    /// The harness needs a permission decision from the user.
    PermissionRequest {
        session_id: String,
        request_id: String,
        tool_name: String,
        description: String,
    },
    /// Recovery intent from attachment history, emitted at most once per attach.
    /// May precede `Attached`. Subscribe to events before attaching. The client
    /// decides whether to send the continuation; the bridge never sends it.
    /// Ordinary history refreshes, empty histories, and active turns do not emit it.
    SessionRecovery {
        session_id: String,
        continuation_message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reconnect_notice: Option<String>,
    },
    /// Session-level status change (idle, generating, tool_running, ...).
    SessionStatus {
        session_id: String,
        status: String,
        /// Soft interrupts queued and not yet delivered, on the snapshot
        /// statuses sent after attach or reconnect. Absent when unknown.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_soft_interrupts: Option<u32>,
    },
    /// Provider request lifecycle. The value uses the daemon's stable display
    /// vocabulary, for example `connecting`, `sending request`, `waiting for
    /// response`, `streaming`, or `retrying (2/4)`.
    ///
    /// This is separate from `SessionStatus`: a session can be `generating`
    /// throughout all of these phases, while clients need the finer progress to
    /// avoid looking stuck before the model emits its first token.
    ConnectionPhase { session_id: String, phase: String },
    /// The provider and model serving the attached session.
    ///
    /// Sent unsolicited after attach, and again whenever the model changes, so
    /// a client can show which model it is talking to without polling.
    ModelInfo {
        session_id: String,
        /// Provider name, e.g. `anthropic`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        /// Model id, e.g. `claude-sonnet-4-20250514`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Reasoning effort, e.g. `high`, for providers that expose it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning_effort: Option<String>,
        /// Credential the session bills against, as resolved by the daemon:
        /// `oauth` or `api_key`. `None` when the provider has no such split
        /// or the daemon did not report it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_method: Option<String>,
        /// Label of the OAuth account the session's requests are routed to,
        /// as chosen by the daemon's account router. Never a credential.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_label: Option<String>,
    },
    /// Reply to `ListModels`: the models this session can switch to.
    Models {
        session_id: String,
        /// Model ids, in the daemon's preferred order.
        models: Vec<String>,
        /// The model currently serving the session, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
    },
    /// Provider/runtime identity and every route the daemon currently exposes.
    RuntimeInfo {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Reasoning effort, e.g. `high`, for providers that expose it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning_effort: Option<String>,
        /// Credential the session bills against (`oauth` or `api_key`), as
        /// resolved by the daemon. Clients must prefer this over guessing
        /// from `routes`, where one model can have both an OAuth and an API
        /// key route.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_method: Option<String>,
        /// Label of the OAuth account the session's requests are routed to,
        /// as chosen by the daemon's account router. Never a credential.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_label: Option<String>,
        routes: Vec<ModelRouteInfo>,
    },
    /// An API-key credential was persisted or removed.
    CredentialUpdated { provider: String, configured: bool },
    /// Reply to `ReadFile`.
    FileContent {
        session_id: String,
        path: String,
        content: String,
        size: u64,
        truncated: bool,
    },
    /// Reply to `FindFiles`.
    Files {
        session_id: String,
        paths: Vec<String>,
    },
    /// Reply to `SearchText`.
    TextMatches {
        session_id: String,
        matches: Vec<TextMatch>,
    },
    /// Reply to `FileStatus`.
    FileStatus {
        session_id: String,
        path: String,
        exists: bool,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modified_ms: Option<u64>,
    },
    /// Reply to `GetTodoState`.
    TodoState {
        session_id: String,
        state: jcode_todo_policy::TodoSnapshot,
    },
    /// Reply to `Compact`: compaction was scheduled.
    ///
    /// Compaction is not synchronous. The daemon summarizes at the next safe
    /// point rather than interrupting a turn mid-flight, so this confirms the
    /// request was accepted, not that the transcript has already shrunk. A
    /// client that wants the result should re-read the history afterwards.
    Compacted {
        session_id: String,
        /// Human-readable status, e.g. why compaction was refused.
        message: String,
    },
    /// A session's title changed, whether set by a client or generated.
    SessionRenamed {
        session_id: String,
        /// The explicit title, absent when it was cleared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// What a client should display, generated when no title is set.
        display_title: String,
    },
    /// Forward-compatibility catch-all: clients must skip this silently.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnsupportedVersion,
    UnknownRequest,
    UnknownSession,
    InvalidRequest,
    Internal,
}
