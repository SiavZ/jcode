// Purpose: Supply interrupts, completion, memory, daemon status and history snapshots to ServerEvent.
// Invariants: Preserve optional history hydration, usage totals, credential labels and empty snapshot omission.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/events/session_events.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/protocol_memory.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
macro_rules! session_events {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            /// Soft interrupt message was injected at a safe point
            #[serde(rename = "soft_interrupt_injected")]
            SoftInterruptInjected {
                /// The injected message content
                content: String,
                /// Optional display role override for the injected content (e.g. "system")
                #[serde(default, skip_serializing_if = "Option::is_none")]
                display_role: Option<String>,
                /// Which injection point: "A" (after stream), "B" (no tools),
                /// "C" (between tools), "D" (after all tools)
                point: String,
                /// Number of tools skipped (only for urgent interrupt at point C)
                #[serde(skip_serializing_if = "Option::is_none")]
                tools_skipped: Option<usize>,
                /// Caller ids of the queued messages combined into this injection, in
                /// queue order. Messages queued without an id contribute nothing.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                client_ids: Vec<String>,
            },

            /// Reply to a `cancel_soft_interrupts` that named `client_ids`. Decided
            /// under the queue lock, so an id is never both cancelled and injected.
            #[serde(rename = "soft_interrupts_cancelled")]
            SoftInterruptsCancelled {
                id: u64,
                /// Requested ids that were still queued and are now removed.
                cancelled: Vec<String>,
                /// Requested ids that were not queued: already injected, or unknown.
                not_queued: Vec<String>,
            },

            /// Reply to `background_tool`.
            #[serde(rename = "background_tool_result")]
            BackgroundToolResult {
                id: u64,
                /// A tool was executing and has been signalled to move to the
                /// background. A tool finishing in the same instant completes normally.
                moved: bool,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tool_call_id: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tool_name: Option<String>,
            },

            /// Soft interrupts still queued when a turn ended. Sent immediately before
            /// the turn's terminal `done`/`error` on the same ordered stream.
            #[serde(rename = "soft_interrupt_queue")]
            SoftInterruptQueue { pending: usize },

            /// Structured abnormal turn outcome, emitted before the terminal Done/Error.
            #[serde(rename = "turn_stopped")]
            TurnStopped {
                reason: TurnStopReason,
                message: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider_stop_reason: Option<String>,
            },

            /// Current turn was interrupted by explicit user cancel.
            ///
            /// This is rendered as a system/status notice (not assistant content),
            /// so it does not blend into streaming model output.
            #[serde(rename = "interrupted")]
            Interrupted,

            /// The provider ended the turn without any visible assistant output,
            /// typically a model-side guardrail/refusal stop (e.g. Anthropic
            /// `stop_reason: "refusal"`), or a reasoning-only response with no final
            /// text. Rendered as a system notice so the user learns why no response
            /// arrived instead of the turn ending silently.
            #[serde(rename = "provider_guardrail")]
            ProviderGuardrail {
                /// Raw provider stop reason, when known (e.g. "refusal").
                #[serde(default, skip_serializing_if = "Option::is_none")]
                stop_reason: Option<String>,
                /// Human-readable explanation for display.
                message: String,
            },

            /// Relevant memory was injected into the conversation
            #[serde(rename = "memory_injected")]
            MemoryInjected {
                /// Number of memories injected
                count: usize,
                /// Exact memory content that was injected
                #[serde(default)]
                prompt: String,
                /// Display-only version of the injected memory content.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                display_prompt: Option<String>,
                /// Character length of injected content
                #[serde(default)]
                prompt_chars: usize,
                /// Age of the precomputed memory payload at injection time
                #[serde(default)]
                computed_age_ms: u64,
            },

            /// Memory activity state update for remote clients.
            #[serde(rename = "memory_activity")]
            MemoryActivity { activity: MemoryActivitySnapshot },

            /// Context compaction occurred (background summary or emergency drop)
            #[serde(rename = "compaction")]
            Compaction {
                /// What triggered it: "background", "hard_compact", "auto_recovery"
                trigger: String,
                /// Token count before compaction
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pre_tokens: Option<u64>,
                /// Token estimate after compaction was applied
                #[serde(default, skip_serializing_if = "Option::is_none")]
                post_tokens: Option<u64>,
                /// Approximate tokens saved by this compaction event
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tokens_saved: Option<u64>,
                /// Time spent compacting in the background (0 for synchronous emergency compaction)
                #[serde(default, skip_serializing_if = "Option::is_none")]
                duration_ms: Option<u64>,
                /// Number of messages dropped (for hard/emergency compaction)
                #[serde(default, skip_serializing_if = "Option::is_none")]
                messages_dropped: Option<usize>,
                /// Number of messages summarized or compacted by this event
                #[serde(default, skip_serializing_if = "Option::is_none")]
                messages_compacted: Option<usize>,
                /// Character count of the persisted summary after compaction
                #[serde(default, skip_serializing_if = "Option::is_none")]
                summary_chars: Option<usize>,
                /// Count of recent messages still kept verbatim after compaction
                #[serde(default, skip_serializing_if = "Option::is_none")]
                active_messages: Option<usize>,
            },

            /// Message/turn completed
            #[serde(rename = "done")]
            Done { id: u64 },

            /// A correlated session close, including closing just one shared
            /// view. Older daemons only sent Done before durable cleanup.
            #[serde(rename = "session_retired")]
            SessionRetired { id: u64 },

            /// A context-only user message was appended and persisted. This is distinct
            /// from `done`: no model turn was started and no turn boundary should be
            /// emitted to API clients.
            #[serde(rename = "context_message_added")]
            ContextMessageAdded { id: u64 },

            /// Another client attached to this session started a turn with this
            /// message. Sent to every other live attachment so each window shows the
            /// prompt (or the auto-poke notice) instead of only the sender seeing it.
            /// Empty `content` only tags the turn: its prompt was blank or shown another way.
            #[serde(rename = "peer_user_message")]
            PeerUserMessage {
                content: String,
                /// Captured owner; a target can publish before its History is delivered.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                session_id: Option<String>,
                /// The turn this message started. Older daemons omit it.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                turn: Option<TurnIdentity>,
            },

            /// Error occurred
            #[serde(rename = "error")]
            Error {
                id: u64,
                message: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                retry_after_secs: Option<u64>,
                /// True only when the server owns automatic usage-limit resumption.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                server_resumes: bool,
            },

            /// Pong response
            #[serde(rename = "pong")]
            Pong {
                id: u64,
                /// Native SSH protocol v1 supports opt-in disconnected turn continuation.
                /// Omitted by older daemons, which a new SSH bridge must reject.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                native_ssh_protocol: Option<u32>,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                capabilities: Vec<String>,
                /// Authoritative connected non-headless users. None on older daemons.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                user_connected_session_ids: Option<Vec<String>>,
                /// Live working directories for connected non-headless user sessions
                /// (needed when a fresh empty session is not yet persisted on disk).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                user_connected_session_dirs: Option<std::collections::BTreeMap<String, String>>,
            },

            /// Current state (debug)
            #[serde(rename = "state")]
            State {
                id: u64,
                session_id: String,
                message_count: usize,
                is_processing: bool,
                /// Soft interrupts queued and not yet injected. Omitted by older daemons.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pending_soft_interrupts: Option<usize>,
            },

            /// Response for debug command
            #[serde(rename = "debug_response")]
            DebugResponse { id: u64, ok: bool, output: String },

            /// All enabled startup MCP servers have finished discovery for this session.
            #[serde(rename = "mcp_ready")]
            McpReady {
                session_id: String,
                tool_count: usize,
                failed_servers: Vec<String>,
            },

            /// MCP status update (sent after background MCP connections complete)
            #[serde(rename = "mcp_status")]
            McpStatus {
                /// Server names with tool counts in "name:count" format
                servers: Vec<String>,
            },

            /// Client debug command forwarded from debug socket to TUI
            #[serde(rename = "client_debug_request")]
            ClientDebugRequest { id: u64, command: String },

            /// Session ID assigned
            #[serde(rename = "session")]
            SessionId { session_id: String },

            /// Server requests that this client/session close itself.
            #[serde(rename = "session_close_requested")]
            SessionCloseRequested { reason: String },

            /// Session display title changed.
            #[serde(rename = "session_renamed")]
            SessionRenamed {
                session_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                title: Option<String>,
                display_title: String,
            },

            /// Full conversation history (response to GetHistory)
            #[serde(rename = "history")]
            History {
                id: u64,
                session_id: String,
                messages: Vec<HistoryMessage>,
                /// When set, `messages` holds only the messages after the first
                /// `messages_base_count` messages, which the client already has (it
                /// sent a matching `history_base`). Absent means a full transcript.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                messages_base_count: Option<usize>,
                /// `images` was omitted because it matches the client's advertised
                /// `history_base.images_fingerprint`; keep the local image set.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                images_unchanged: bool,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                images: Vec<jcode_session_types::RenderedImage>,
                /// Provider name (e.g. "anthropic", "openai")
                #[serde(skip_serializing_if = "Option::is_none")]
                provider_name: Option<String>,
                /// Model name (e.g. "claude-sonnet-4-20250514")
                #[serde(skip_serializing_if = "Option::is_none")]
                provider_model: Option<String>,
                /// Bound gateway identity in a model catalog reply. The display
                /// name alone can refer to an entire provider family.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                gateway_route: Option<jcode_provider_core::RouteSelection>,
                /// Available models for this provider
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                available_models: Vec<String>,
                /// Route metadata for available models
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                available_model_routes: Vec<jcode_provider_core::ModelRoute>,
                /// Authoritative service tiers from the live provider, including an empty unsupported list.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                available_service_tiers: Option<Vec<String>>,
                /// Connected MCP server names
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                mcp_servers: Vec<String>,
                /// Available skill names
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                skills: Vec<String>,
                /// Total session token usage (input, output)
                #[serde(skip_serializing_if = "Option::is_none")]
                total_tokens: Option<(u64, u64)>,
                /// Detailed persisted token usage totals for diagnostics and cache stats.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                token_usage_totals: Option<TokenUsageTotals>,
                /// All session IDs on the server
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                all_sessions: Vec<String>,
                /// Number of connected clients
                #[serde(skip_serializing_if = "Option::is_none")]
                client_count: Option<usize>,
                /// Whether this session is in canary/self-dev mode
                #[serde(skip_serializing_if = "Option::is_none")]
                is_canary: Option<bool>,
                /// Server binary version string (e.g. "v0.1.123 (abc1234)")
                #[serde(skip_serializing_if = "Option::is_none")]
                server_version: Option<String>,
                /// Server name for multi-server support (e.g. "blazing")
                #[serde(skip_serializing_if = "Option::is_none")]
                server_name: Option<String>,
                /// Server icon for display (e.g. "🔥")
                #[serde(skip_serializing_if = "Option::is_none")]
                server_icon: Option<String>,
                /// Whether a newer server binary is available on disk
                #[serde(skip_serializing_if = "Option::is_none")]
                server_has_update: Option<bool>,
                /// Whether the session was interrupted mid-generation (crashed/disconnected while processing)
                #[serde(skip_serializing_if = "Option::is_none")]
                was_interrupted: Option<bool>,
                /// Server-owned reload recovery directive for this session, if a reconnect should continue automatically.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                reload_recovery: Option<ReloadRecoverySnapshot>,
                /// Last observed actual connection type for this session (e.g. websocket, https/sse)
                #[serde(skip_serializing_if = "Option::is_none")]
                connection_type: Option<String>,
                /// Last observed provider-supplied status detail for this session.
                #[serde(skip_serializing_if = "Option::is_none")]
                status_detail: Option<String>,
                /// Upstream provider (e.g., which provider OpenRouter routed to, or calculated preference)
                #[serde(skip_serializing_if = "Option::is_none")]
                upstream_provider: Option<String>,
                /// Server-resolved billing credential for this session: `Oauth`
                /// (subscription) vs `ApiKey` (cost-based), or `None` when the active
                /// provider has no OAuth-vs-API-key distinction. Lets remote clients
                /// render usage/billing without re-deriving it from the provider name.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                resolved_credential: Option<jcode_provider_core::ResolvedCredential>,
                /// Authoritative selected model-provider OAuth account email, shared
                /// only while daemon usage telemetry is enabled. Never a credential.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider_oauth_email: Option<ProviderOAuthEmail>,
                /// Authoritative live provider OAuth account label, independent of telemetry.
                /// None means the provider has no known OAuth account label.
                #[serde(default)]
                provider_oauth_account_label: Option<String>,
                /// Reasoning effort for providers that expose it
                #[serde(skip_serializing_if = "Option::is_none")]
                reasoning_effort: Option<String>,
                /// Service tier override for OpenAI models
                #[serde(skip_serializing_if = "Option::is_none")]
                service_tier: Option<String>,
                /// Per-provider account selected for this session.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                account_labels: Vec<SessionAccountInfo>,
                /// Session-scoped preferred model for subagents.
                #[serde(skip_serializing_if = "Option::is_none")]
                subagent_model: Option<String>,
                #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
                agent_model_overrides: std::collections::BTreeMap<String, String>,
                /// Session-scoped automatic review toggle.
                #[serde(skip_serializing_if = "Option::is_none")]
                autoreview_enabled: Option<bool>,
                /// Session-scoped automatic judge toggle.
                #[serde(skip_serializing_if = "Option::is_none")]
                autojudge_enabled: Option<bool>,
                /// Active compaction mode for this session
                #[serde(default)]
                compaction_mode: jcode_config_types::CompactionMode,
                /// Current live processing state for this session, if known.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                activity: Option<SessionActivitySnapshot>,
                /// Session-scoped side panel pages and active focus state
                #[serde(default, skip_serializing_if = "snapshot_is_empty")]
                side_panel: SidePanelSnapshot,
                /// Session-scoped agent applet instances.
                #[serde(default, skip_serializing_if = "applets_is_empty")]
                applets: jcode_applet_types::AgentApplets,
            },

            /// Expanded compacted-history window (response to GetCompactedHistory).
            #[serde(rename = "compacted_history")]
            CompactedHistory {
                id: u64,
                session_id: String,
                messages: Vec<HistoryMessage>,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                images: Vec<jcode_session_types::RenderedImage>,
                compacted_total: usize,
                compacted_visible: usize,
                compacted_remaining: usize,
                #[serde(default)]
                compacted_hidden_prompts: usize,
            },

            /// Side panel state changed for the active session
            #[serde(rename = "side_panel_state")]
            SidePanelState { snapshot: SidePanelSnapshot },

            /// Agent applet instances changed for the active session (full snapshot).
            #[serde(rename = "applet_state")]
            AppletState {
                session_id: String,
                snapshot: jcode_applet_types::AgentApplets,
            },
        }
    };
}
