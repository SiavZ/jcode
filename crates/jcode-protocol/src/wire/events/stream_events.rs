// Purpose: Supply turn envelopes, control replies, text, tool, provider and swarm updates to ServerEvent.
// Invariants: Keep recursive event identity, optional recovery cursors, additive usage fields and stream boundaries intact.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/events/stream_events.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
macro_rules! stream_events {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            /// Authoritative attachment boundary, sent before the corresponding History.
            #[serde(rename = "turn_state")]
            TurnState {
                session_id: String,
                runtime_generation: String,
                turn_id: Option<u64>,
                latest_turn_id: u64,
            },
            /// Published before any output from an accepted server turn.
            #[serde(rename = "turn_started")]
            TurnStarted { identity: TurnIdentity },
            /// All events owned by a turn, including its terminal, share this scope.
            #[serde(rename = "turn_event")]
            TurnEvent {
                identity: TurnIdentity,
                event: Box<ServerEvent>,
                /// Recovery fence for a failed turn. Older daemons omit it.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                usage_recovery: Option<UsageRecoveryCursor>,
            },
            /// Serialized todo card snapshot containing todos, plan, and goals.
            #[serde(rename = "todos")]
            Todos {
                session_id: String,
                payload: String,
                /// True when this daemon sends a fresh snapshot whenever the stored
                /// todo state changes, so the client need not poll. Absent on older
                /// daemons, which only answer `get_todos`.
                #[serde(default, skip_serializing_if = "is_false")]
                pushes: bool,
            },
            #[serde(rename = "account_usage")]
            AccountUsage {
                id: u64,
                anthropic: Vec<AccountUsageSnapshot>,
                openai: Vec<AccountUsageSnapshot>,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                recoveries: Vec<AccountUsageRecovery>,
                /// Provider CLI logins that are not saved jcode accounts (the Claude
                /// Code CLI), with the quota windows they last reported. Absent until
                /// one reported and on older daemons.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                cli_accounts: Vec<jcode_provider_core::cli_usage::CliAccountUsage>,
            },
            #[serde(rename = "runtime_command_result")]
            RuntimeCommandResult {
                id: u64,
                command: String,
                data: serde_json::Value,
                message: String,
            },
            #[serde(rename = "tools")]
            Tools {
                id: u64,
                tools: Vec<SessionToolDefinition>,
            },
            #[serde(rename = "tool_call")]
            ToolCall {
                session_id: String,
                call_id: String,
                name: String,
                input: serde_json::Value,
            },
            /// An autonomous wake was requested. In external wake mode this event is
            /// emitted instead of starting or injecting into a turn.
            #[serde(rename = "wake_requested")]
            WakeRequested {
                session_id: String,
                reason: String,
                notification: String,
            },

            /// Acknowledgment of request
            #[serde(rename = "ack")]
            Ack { id: u64 },

            #[serde(rename = "rewind_checkpoints")]
            RewindCheckpoints {
                id: u64,
                session_id: String,
                checkpoints: Vec<RewindCheckpoint>,
            },

            /// Session-wide invalidation; clients must refresh history and preserve held input as drafts.
            #[serde(rename = "conversation_replaced")]
            ConversationReplaced { session_id: String },

            /// Sent after replacement History for modes that restore conversation.
            #[serde(rename = "rewind_complete")]
            RewindComplete {
                id: u64,
                session_id: String,
                result: RewindResult,
            },

            /// Authoritative worker routing after a successful session preference update.
            #[serde(rename = "agent_models_changed")]
            AgentModelsChanged {
                id: u64,
                session_id: String,
                #[serde(default)]
                overrides: std::collections::BTreeMap<String, String>,
            },

            /// Streaming text delta
            #[serde(rename = "text_delta")]
            TextDelta { text: String },

            /// Assistant text message boundary within a provider response.
            #[serde(rename = "text_done")]
            TextDone,

            /// Streaming reasoning/thinking delta (raw, unformatted model text).
            ///
            /// Unlike [`ServerEvent::TextDelta`], this carries the model's reasoning as
            /// raw text deltas so the client can render the in-progress line live
            /// (token-by-token) rather than waiting for a whole line to complete. The
            /// client is responsible for the dim+italic styling. Clients that predate
            /// this event simply ignore it (reasoning is still persisted as a
            /// history-only trace and shown when the message commits).
            #[serde(rename = "reasoning_delta")]
            ReasoningDelta { text: String },

            /// Reasoning/thinking finished for the current step. Lets the client close
            /// its live reasoning region (flush the partial line, add separators) before
            /// normal output or a tool call begins.
            #[serde(rename = "reasoning_done")]
            ReasoningDone {
                /// Wall-clock reasoning duration in seconds, when known.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                duration_secs: Option<f64>,
            },

            /// Replace the current turn's streamed text content, for example when a
            /// provider retry rolls back a partial response.
            #[serde(rename = "text_replace")]
            TextReplace { text: String },

            /// Source-aware correction of a completed provider message. Unlike the
            /// legacy response-wide replacement, preserve everything before an exact
            /// trailing old_text match (including already committed messages).
            #[serde(rename = "text_suffix_replace")]
            TextSuffixReplace { old_text: String, new_text: String },

            /// Tool call started
            #[serde(rename = "tool_start")]
            ToolStart { id: String, name: String },

            /// Tool input delta (streaming JSON)
            #[serde(rename = "tool_input")]
            ToolInput {
                #[serde(default, skip_serializing_if = "Option::is_none")]
                id: Option<String>,
                delta: String,
            },

            /// Tool call ended, now executing
            #[serde(rename = "tool_exec")]
            ToolExec { id: String, name: String },

            /// Tool execution completed
            #[serde(rename = "tool_done")]
            ToolDone {
                id: String,
                name: String,
                output: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// Rendered images produced during the live turn, including image-bearing
            /// tool results and provider-native image generation. Lets remote clients
            /// render them inline immediately instead of waiting for History reload.
            #[serde(rename = "side_pane_images")]
            SidePaneImages {
                session_id: String,
                images: Vec<jcode_session_types::RenderedImage>,
            },

            /// Image generated by a provider-native image generation tool.
            #[serde(rename = "generated_image")]
            GeneratedImage {
                id: String,
                path: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                metadata_path: Option<String>,
                output_format: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                revised_prompt: Option<String>,
            },

            /// Batch tool progress update, including currently-running subcalls
            #[serde(rename = "batch_progress")]
            BatchProgress { progress: BatchProgress },

            /// Token usage update
            #[serde(rename = "tokens")]
            TokenUsage {
                input: u64,
                output: u64,
                /// A remote loop supplied only its final response. Its counters and
                /// price describe that response, never the entire turn or session.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                response_only: bool,
                /// Full prompt including cache reads and writes exactly once, resolved
                /// while the request's transport (not just its display name) is known.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                prompt_tokens: Option<u64>,
                #[serde(skip_serializing_if = "Option::is_none")]
                cache_read_input: Option<u64>,
                #[serde(skip_serializing_if = "Option::is_none")]
                cache_creation_input: Option<u64>,
                /// Breakdown of `cache_creation_input`, never added to that total.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                cache_write_ttls: Option<jcode_message_types::CacheWriteTtls>,
                /// Per-response coverage, never an increment to add on each frame.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pricing: Option<UsagePricingStatus>,
                /// Authoritative session context budget after applying its override.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                effective_budget: Option<usize>,
            },

            /// Prompt-shape signature for the API request that will later report token
            /// usage. Remote clients use this to diagnose KV-cache misses.
            #[serde(rename = "kv_cache_request")]
            KvCacheRequest {
                system_static_hash: u64,
                tools_hash: u64,
                messages_hash: u64,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                message_hashes: Vec<u64>,
                message_count: usize,
                tool_count: usize,
                #[serde(default)]
                system_static_chars: usize,
                #[serde(default)]
                tools_json_chars: usize,
                #[serde(default)]
                messages_json_chars: usize,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                ephemeral_hash: Option<u64>,
                #[serde(default)]
                ephemeral_chars: usize,
                #[serde(default)]
                ephemeral_message_count: usize,
            },

            /// Daemon-classified KV (prompt) cache miss for the request that just
            /// completed. Emitted after `tokens`. `reason` is a stable snake_case id
            /// (e.g. `prefix_changed`, `tools_changed`, `expired`, `model_switch`).
            #[serde(rename = "kv_cache_miss")]
            KvCacheMiss {
                reason: String,
                /// True when the harness itself changed the cached prefix.
                harness_caused: bool,
                missed_tokens: u64,
                expected_tokens: u64,
                read_tokens: u64,
                /// Documented intentional invalidation that explains the miss.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                documented_cause: Option<String>,
                /// Ready-to-display one-line summary.
                message: String,
            },

            /// Active transport/connection type for the current stream
            #[serde(rename = "connection_type")]
            ConnectionType {
                connection: String,
                /// Per-request comparison, not a hash or a session-wide transport hint.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                cache: Option<jcode_message_types::cache::CacheEvidence>,
            },

            /// Connection phase update (authenticating, connecting, waiting, etc.)
            #[serde(rename = "connection_phase")]
            ConnectionPhase { phase: String },

            /// Provider-supplied human-readable transport detail for the current stream.
            #[serde(rename = "status_detail")]
            StatusDetail { detail: String },

            /// Effective tier reported for a request, alongside its configured tier.
            #[serde(rename = "service_tier_reported")]
            ServiceTierReported {
                requested: Option<String>,
                tier: String,
            },

            /// Provider has finished the visible assistant message, but the turn may still be
            /// finalizing bookkeeping such as session IDs or completion trailers.
            ///
            /// `stop_reason` carries the provider's own reason when it supplied one
            /// (e.g. Anthropic `end_turn`, `tool_use`, `max_tokens`). It must be
            /// forwarded rather than dropped: `max_tokens` is the only signal that a
            /// turn was truncated by the output budget, and headless consumers
            /// (`run --ndjson`) have no other way to detect it.
            #[serde(rename = "message_end")]
            MessageEnd {
                #[serde(default, skip_serializing_if = "Option::is_none")]
                stop_reason: Option<String>,
            },

            /// A transient transport fault interrupted the provider stream mid-response
            /// and the provider is retrying the request from the top. The client must
            /// discard all partial output from the current attempt (streamed text,
            /// reasoning, in-progress tool calls) so the replayed response renders
            /// cleanly instead of duplicating.
            #[serde(rename = "retry_rollback")]
            RetryRollback { attempt: u32, max: u32 },

            /// Upstream provider info (e.g., which provider OpenRouter routed to).
            /// A model-bearing observation describes the serving route, not a
            /// ModelChanged acknowledgement or a request to change the saved model.
            #[serde(rename = "upstream_provider")]
            UpstreamProvider {
                provider: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                auth_method: Option<jcode_provider_core::ServingAuth>,
            },

            /// Swarm status update (subagent/session lifecycle info)
            #[serde(rename = "swarm_status")]
            SwarmStatus { members: Vec<SwarmMemberStatus> },

            /// Full swarm plan snapshot for synchronization and UI rendering.
            #[serde(rename = "swarm_plan")]
            SwarmPlan {
                swarm_id: String,
                version: u64,
                items: Vec<PlanItem>,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                participants: Vec<String>,
                #[serde(skip_serializing_if = "Option::is_none")]
                reason: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                summary: Option<PlanGraphStatus>,
            },

            /// Plan proposal payload delivered to the coordinator.
            #[serde(rename = "swarm_plan_proposal")]
            SwarmPlanProposal {
                swarm_id: String,
                proposer_session: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                proposer_name: Option<String>,
                items: Vec<PlanItem>,
                summary: String,
                proposal_key: String,
            },
        }
    };
}
