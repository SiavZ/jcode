// Purpose: Supply tool, turn, rewind, attachment, history and input operations to Request.
// Invariants: Preserve passive focus flags, legacy subscribe defaults and optional interrupt identifiers.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/session_requests.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/screen.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
macro_rules! session_requests {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            /// Passive latest-state metadata. Never starts a turn or cancels generation.
            #[serde(rename = "screen_context")]
            ScreenContext {
                id: u64,
                session_id: String,
                action: ScreenContextAction,
            },
            #[serde(rename = "configure_tools")]
            ConfigureTools { id: u64, tools: SessionToolConfig },
            #[serde(rename = "list_tools")]
            ListTools { id: u64 },
            #[serde(rename = "tool_result")]
            ToolResult {
                id: u64,
                call_id: String,
                output: String,
                #[serde(default)]
                error: Option<String>,
            },
            /// Send a message to the agent
            #[serde(rename = "message")]
            Message {
                id: u64,
                content: String,
                /// Out-of-band client provenance for rendering. Never part of provider input.
                #[serde(default, skip_serializing_if = "is_false")]
                jarvis_voice: bool,
                /// Images and videos as `(MIME type, standard base64)` pairs.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                images: Vec<(String, String)>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                system_reminder: Option<String>,
                /// Skill selected by the client for this and subsequent turns. The
                /// daemon resolves the name against its own skill registry.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                active_skill: Option<String>,
                /// Append the user message as context only. The daemon persists it and
                /// acknowledges it without starting a model turn.
                #[serde(default, skip_serializing_if = "is_false")]
                no_reply: bool,
                /// `Some(true)`: a person typed this prompt just now. `Some(false)`:
                /// the client sent it by itself (a loop, a poke, a resend). `None`:
                /// the client does not know. Only a person's prompt lifts the
                /// refusal a lost tool approval leaves.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                typed: Option<bool>,
            },

            /// Cancel current generation
            #[serde(rename = "cancel")]
            Cancel {
                id: u64,
                /// Cancel only while this is the session's latest turn. Older
                /// daemons ignore it and cancel whatever runs.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                turn: Option<TurnIdentity>,
                /// The client sends the same turn again, e.g. after a stalled
                /// stream. Otherwise the user is done with it.
                #[serde(default, skip_serializing_if = "is_false")]
                retry: bool,
                /// The client closes this session: cancel what it started
                /// itself, and anything no other client is attached to see.
                /// Needs no subscription. Older daemons ignore it as above.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                close: Option<String>,
            },

            /// Move the currently executing tool to background
            #[serde(rename = "background_tool")]
            BackgroundTool { id: u64 },

            /// Soft interrupt: inject message at next safe point without cancelling
            #[serde(rename = "soft_interrupt")]
            SoftInterrupt {
                id: u64,
                content: String,
                /// Out-of-band client provenance for rendering. Never part of provider input.
                #[serde(default, skip_serializing_if = "is_false")]
                jarvis_voice: bool,
                /// Images and videos as `(MIME type, standard base64)` pairs.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                images: Vec<(String, String)>,
                /// If true, can skip remaining tools at injection point C
                #[serde(default)]
                urgent: bool,
                /// Opaque caller id, echoed in `soft_interrupt_injected` and accepted
                /// by a filtered `cancel_soft_interrupts`.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_id: Option<String>,
            },

            /// Cancel pending soft interrupts (remove from server queue before injection).
            ///
            /// Without `client_ids` every queued interrupt is dropped and the request
            /// is acknowledged. With `client_ids` only the matching ones are dropped,
            /// and the daemon answers with `soft_interrupts_cancelled`.
            #[serde(rename = "cancel_soft_interrupts")]
            CancelSoftInterrupts {
                id: u64,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_ids: Option<Vec<String>>,
            },

            /// Clear conversation history
            #[serde(rename = "clear")]
            Clear { id: u64 },

            /// Rewind conversation history to the given 1-based message index.
            #[serde(rename = "rewind")]
            Rewind { id: u64, message_index: usize },

            /// Undo the most recent rewind, if one is available.
            #[serde(rename = "rewind_undo")]
            RewindUndo { id: u64 },

            /// List durable checkpoints taken before user prompts in this session.
            #[serde(rename = "list_rewind_checkpoints")]
            ListRewindCheckpoints { id: u64 },

            /// Restore state before a user prompt, addressed by its stable checkpoint ID.
            #[serde(rename = "rewind_checkpoint")]
            RewindCheckpoint {
                id: u64,
                checkpoint_id: String,
                mode: RewindMode,
            },

            /// Health check
            #[serde(rename = "ping")]
            Ping { id: u64 },

            /// Get current state (debug)
            #[serde(rename = "state")]
            GetState { id: u64 },

            /// Fetch the attached session's todo card without locking its agent.
            #[serde(rename = "get_todos")]
            GetTodos { id: u64 },

            /// Report whether this client's window has focus. Sent only to servers
            /// that advertise [`crate::CLIENT_FOCUS_CAPABILITY`]; never acknowledged.
            ///
            /// `hidden` says an unfocused window is known to be out of sight (another
            /// workspace, a background multiplexer window, the display off), which
            /// lets the server batch its stream more coarsely. Absent means not known
            /// to be hidden, so older clients and servers interoperate unchanged.
            #[serde(rename = "client_focus")]
            ClientFocus {
                id: u64,
                focused: bool,
                #[serde(default, skip_serializing_if = "is_false")]
                hidden: bool,
            },

            /// Execute a debug command (debug socket only)
            #[serde(rename = "debug_command")]
            DebugCommand {
                id: u64,
                command: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                session_id: Option<String>,
            },

            /// Execute a client debug command (forwarded to TUI)
            #[serde(rename = "client_debug_command")]
            ClientDebugCommand { id: u64, command: String },

            /// Response from TUI for client debug command
            #[serde(rename = "client_debug_response")]
            ClientDebugResponse { id: u64, output: String },

            /// Subscribe to events (for TUI clients)
            #[serde(rename = "subscribe")]
            Subscribe {
                id: u64,
                /// Named agent profile, resolved on the server for new sessions only.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                agent_profile_name: Option<String>,
                /// Full system prompt override for a new session only.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                system_prompt: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tool_allowlist: Option<Vec<String>>,
                /// Opt in to PDF panel payloads. Older clients only accept Markdown.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_pdf_panels: bool,
                /// Desktop can render user_response tool calls as inline answers.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_user_response: bool,
                /// The TUI renders `ask_user` question dialogs and answers them.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_ask_user: bool,
                /// The client has no account-router countdown of its own (Desktop,
                /// SDK). On a usage/rate-limit failure the server switches to the next
                /// pool-approved account and retries the turn itself.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_server_failover: bool,
                /// Accept runtime-generation and turn-scoped events. Legacy readers get flat events.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_turn_identity: bool,
                /// This client sends `set_tool_approval` once it is attached. Until
                /// then the target's gated calls already wait for its answer.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                routes_tool_approvals: bool,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                working_dir: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                selfdev: Option<bool>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session_id: Option<String>,
                /// Attach only to the named in-memory agent. Never restore or create a session.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                require_live: bool,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_instance_id: Option<String>,
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                client_has_local_history: bool,
                /// Prefix of the transcript the client already rendered locally. When
                /// it matches the server's view, History carries only the messages
                /// after it (`messages_base_count`), instead of the full transcript.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                history_base: Option<crate::HistoryBase>,
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                allow_session_takeover: bool,
                /// Legacy ownership hint, retained for wire compatibility. Disconnects
                /// only mark a session crashed when they interrupt unfinished processing,
                /// regardless of this flag. Unless continuation is requested,
                /// idle/completed sessions close normally.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                crash_on_disconnect: bool,
                /// Keep the live session and any running turn when this transport
                /// disconnects.
                /// Opt-in for remote clients only. Idle sessions remain available for
                /// swarm reports and wake turns. Reattachment uses persisted history
                /// plus future live events, not replay of missed deltas. This does not
                /// survive daemon termination.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                continue_on_disconnect: bool,
                /// Terminal-identifying env vars (tmux/zellij/kitty/DISPLAY/...) captured
                /// from the connecting client so the server can route spawn/focus hooks
                /// to the client's terminal instead of its own stale startup env (#405).
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                terminal_env: Vec<(String, String)>,
                /// Account pins for a new session (`--account`), as (provider, label).
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                account_pins: Vec<(String, String)>,
                /// Opt in to per-session account events (`session_account_changed`).
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                supports_session_accounts: bool,
                /// Connecting app name from the API Hello (e.g. `jcode-ios/0.3.0`).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_name: Option<String>,
                /// MCP servers the client supplies for this session only (ACP
                /// `mcpServers`), as Claude Code `mcpServers` entries keyed by name:
                /// `{command, args, env}` or `{type: "http", url, headers}`. Every
                /// Subscribe carries the authoritative set. Env and headers may hold
                /// credentials, so `Debug` redacts this field.
                #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
                mcp_servers: std::collections::BTreeMap<String, serde_json::Value>,
            },

            /// Declare that this client is intentionally detaching before its transport
            /// closes. Retained for compatibility with older servers that use
            /// `crash_on_disconnect` for idle sessions too.
            #[serde(rename = "prepare_disconnect")]
            PrepareDisconnect { id: u64 },

            /// Get full conversation history (for TUI sync on connect)
            #[serde(rename = "get_history")]
            GetHistory { id: u64 },

            /// Get only provider/model metadata and available models.
            #[serde(rename = "get_model_catalog")]
            GetModelCatalog {
                id: u64,
                /// Older clients cannot decode new event variants. Only clients that
                /// explicitly opt in receive incremental model_usage_updated events.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                subscribe_usage_updates: bool,
            },

            /// Get a bounded view of compacted historical messages for lazy transcript expansion.
            #[serde(rename = "get_compacted_history")]
            GetCompactedHistory {
                id: u64,
                /// Expand a recent remote window rather than archived compaction.
                #[serde(default)]
                recent_history: bool,
                /// Number of leading compacted messages the client wants rendered before the live tail.
                visible_messages: usize,
            },

            /// Trigger server hot reload (build new version, restart)
            #[serde(rename = "reload")]
            Reload {
                id: u64,
                /// When `true` (the default for backward compatibility), the server
                /// reloads unconditionally. When `false`, the server only reloads if it
                /// detects a strictly-newer reload candidate binary, so callers like
                /// `jcode server reload` can request a graceful upgrade without risking
                /// a downgrade (e.g. a newer self-dev daemon next to an older release).
                #[serde(default = "default_true")]
                force: bool,
            },

            /// Optional local packaged-runtime upgrade. Distinct from `reload` so old
            /// daemons reject it without invoking the legacy interrupting reload path.
            /// The server validates this explicit executable and only replaces itself
            /// if it is strictly newer and an atomic idle reservation succeeds.
            #[serde(rename = "upgrade_runtime")]
            UpgradeRuntime { id: u64, candidate: String },

            /// Resume a specific session by ID
            #[serde(rename = "resume_session")]
            ResumeSession {
                id: u64,
                session_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_instance_id: Option<String>,
                #[serde(default)]
                client_has_local_history: bool,
                #[serde(default)]
                allow_session_takeover: bool,
                /// Connecting app name from the API Hello (e.g. `jcode-ios/0.3.0`).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                client_name: Option<String>,
            },

            /// Resume/continue every live session that was interrupted and would
            /// auto-continue on a reload (e.g. crashed/errored mid-turn). This is the
            /// on-demand equivalent of the automatic post-reload recovery sweep.
            #[serde(rename = "resume_all_sessions")]
            ResumeAllSessions { id: u64 },

            /// Deliver a scheduled task to a currently live session.
            #[serde(rename = "notify_session")]
            NotifySession {
                id: u64,
                session_id: String,
                message: String,
            },

            /// The user pressed something in an agent-mounted applet instance. The
            /// server stores `state`, then wakes the agent (or resolves a waiting
            /// `applet` tool call).
            #[serde(rename = "applet_action")]
            AppletAction {
                id: u64,
                session_id: String,
                instance: String,
                action: jcode_applet_types::Action,
                #[serde(default)]
                state: serde_json::Value,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                source_key: Option<String>,
            },

            /// The user closed an agent-mounted applet instance. No agent wake.
            #[serde(rename = "close_applet")]
            CloseApplet {
                id: u64,
                session_id: String,
                instance: String,
            },

            /// Inject externally transcribed text into a live TUI session.
            #[serde(rename = "transcript")]
            Transcript {
                id: u64,
                text: String,
                #[serde(default)]
                mode: TranscriptMode,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                session_id: Option<String>,
            },

            /// Live push-to-talk state for a TUI session (waveform, live text).
            /// Fire-and-forget: the server answers `Done` once it has fanned out.
            #[serde(rename = "voice_activity")]
            VoiceActivity {
                id: u64,
                session_id: String,
                activity: VoiceActivity,
            },

            /// Execute a shell command from `!cmd` in the active remote session.
            #[serde(rename = "input_shell")]
            InputShell { id: u64, command: String },
        }
    };
}
