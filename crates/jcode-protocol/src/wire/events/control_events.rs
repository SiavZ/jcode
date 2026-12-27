// Purpose: Supply reload, routing, account, communication and interactive prompt responses to ServerEvent.
// Invariants: Retain explicit event names, optional routing data, task summaries and correlated prompt identifiers.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
macro_rules! control_events {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            /// Server is reloading (clients should reconnect)
            #[serde(rename = "reloading")]
            Reloading {
                /// New socket path to connect to (if different)
                #[serde(skip_serializing_if = "Option::is_none")]
                new_socket: Option<String>,
            },

            /// Progress update during server reload
            #[serde(rename = "reload_progress")]
            ReloadProgress {
                /// Step name (e.g., "git_pull", "cargo_build", "exec")
                step: String,
                /// Human-readable message
                message: String,
                /// Whether this step succeeded (None = in progress)
                #[serde(skip_serializing_if = "Option::is_none")]
                success: Option<bool>,
                /// Output from the step (stdout/stderr)
                #[serde(skip_serializing_if = "Option::is_none")]
                output: Option<String>,
            },

            /// Session context cap changed, including the authoritative budget.
            #[serde(rename = "context_cap_changed")]
            ContextCapChanged {
                id: u64,
                session_id: String,
                /// Normalized override, null when cleared.
                max_context_tokens: Option<usize>,
                effective_budget: usize,
            },

            /// Model changed (response to cycle_model)
            #[serde(rename = "model_changed")]
            ModelChanged {
                id: u64,
                model: String,
                /// Exact route for externally applied native picker choices.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                route_selection: Option<jcode_provider_core::RouteSelection>,
                #[serde(skip_serializing_if = "Option::is_none")]
                provider_name: Option<String>,
                /// The server's resolved context window for the active route, in tokens.
                ///
                /// A remote client cannot derive this itself: its local provider is an
                /// inert placeholder with no model catalog, so asking it returns the
                /// generic 200K default. The server owns the real provider, so it
                /// reports the number directly. Measured on a pinned
                /// `stealth/space-bunny-alpha@Stealth` route whose catalog entry carries
                /// context_length 1000000, the panel showed 200000 with this absent.
                ///
                /// Omitted when unknown, so older peers stay compatible.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                context_window: Option<u64>,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
                /// Credential the switched-to route will bill against (OAuth vs API
                /// key). Lets clients update the auth badge on an OAuth<->API switch.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                resolved_credential: Option<jcode_provider_core::ResolvedCredential>,
                /// Effective OAuth identity for the selected model-provider account.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider_oauth_email: Option<ProviderOAuthEmail>,
                /// Authoritative live provider OAuth account label, independent of telemetry.
                /// None means the provider has no known OAuth account label.
                #[serde(default)]
                provider_oauth_account_label: Option<String>,
                /// Effort the switched-to model runs with. A switch can clear an
                /// effort the new model does not advertise, so clients must not keep
                /// showing the old one. Always serialized (`null` = no effort) so a
                /// client can tell "cleared" from an older server that omits it.
                #[serde(default)]
                reasoning_effort: Option<String>,
            },

            /// Reasoning effort changed (response to set_reasoning_effort)
            #[serde(rename = "reasoning_effort_changed")]
            ReasoningEffortChanged {
                id: u64,
                #[serde(skip_serializing_if = "Option::is_none")]
                effort: Option<String>,
                /// Updated model ID when changing effort switches to a sibling model
                /// variant (for example Antigravity `gemini-4-neon-low` -> `gemini-4-neon-medium`).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// Service tier changed (response to set_service_tier)
            #[serde(rename = "service_tier_changed")]
            ServiceTierChanged {
                id: u64,
                /// Accepted but waiting for access to session configuration, not applied.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                pending: bool,
                #[serde(skip_serializing_if = "Option::is_none")]
                service_tier: Option<String>,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// Transport changed (response to set_transport)
            #[serde(rename = "transport_changed")]
            TransportChanged {
                id: u64,
                #[serde(skip_serializing_if = "Option::is_none")]
                transport: Option<String>,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// Compaction mode changed (response to set_compaction_mode)
            #[serde(rename = "compaction_mode_changed")]
            CompactionModeChanged {
                id: u64,
                mode: jcode_config_types::CompactionMode,
                #[serde(skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// Usage delta for a route, independent of catalog availability or Agent locks.
            #[serde(rename = "model_usage_updated")]
            ModelUsageUpdated {
                route: jcode_provider_core::ModelRoute,
            },

            /// Credentials changed server-wide, allowing held turns to retry.
            #[serde(rename = "credentials_changed")]
            CredentialsChanged {
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                account_label: Option<String>,
            },

            /// Session account selection changed for session-account-aware clients.
            #[serde(rename = "session_account_changed")]
            SessionAccountChanged {
                provider: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                label: Option<String>,
                #[serde(default, skip_serializing_if = "is_false")]
                pinned: bool,
                #[serde(default, skip_serializing_if = "is_false")]
                is_default: bool,
                /// See `SessionAccountInfo::home`.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                home: Option<Box<SessionAccountInfo>>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                reason: Option<String>,
            },

            /// Available models updated (pushed after auth changes)
            #[serde(rename = "available_models_updated")]
            AvailableModelsUpdated {
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider_name: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider_model: Option<String>,
                available_models: Vec<String>,
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                available_model_routes: Vec<jcode_provider_core::ModelRoute>,
            },

            /// Notification from another agent (file conflict, message, shared context)
            #[serde(rename = "notification")]
            Notification {
                /// Session ID of the agent that triggered the notification
                from_session: String,
                /// Friendly name of the agent (e.g., "fox")
                #[serde(skip_serializing_if = "Option::is_none")]
                from_name: Option<String>,
                /// Type of notification
                notification_type: NotificationType,
                /// Human-readable message describing what happened
                message: String,
            },

            /// External transcript text targeted at the active TUI input.
            #[serde(rename = "transcript")]
            Transcript { text: String, mode: TranscriptMode },

            /// Push-to-talk captured outside this client (e.g. `jcode companion`).
            #[serde(rename = "voice_activity")]
            VoiceActivity { activity: VoiceActivity },

            /// Completed `!cmd` shell execution for a connected remote client.
            #[serde(rename = "input_shell_result")]
            InputShellResult { result: InputShellResult },

            /// Response to comm_read request
            #[serde(rename = "comm_context")]
            CommContext {
                id: u64,
                /// Shared context entries
                entries: Vec<ContextEntry>,
            },

            /// Response to comm_list request
            #[serde(rename = "comm_members")]
            CommMembers { id: u64, members: Vec<AgentInfo> },

            /// Response to comm_list_swarms and comm_set_swarm_label requests
            #[serde(rename = "comm_swarms")]
            CommSwarms { id: u64, swarms: Vec<SwarmInfo> },

            /// Response to comm_list_channels request
            #[serde(rename = "comm_channels")]
            CommChannels {
                id: u64,
                channels: Vec<SwarmChannelInfo>,
            },

            /// Response to comm_summary request
            #[serde(rename = "comm_summary_response")]
            CommSummaryResponse {
                id: u64,
                session_id: String,
                tool_calls: Vec<ToolCallSummary>,
            },

            /// Response to comm_status request
            #[serde(rename = "comm_status_response")]
            CommStatusResponse {
                id: u64,
                snapshot: AgentStatusSnapshot,
            },

            /// Response to comm_report request
            #[serde(rename = "comm_report_response")]
            CommReportResponse {
                id: u64,
                status: String,
                message: String,
            },

            /// Response to comm_plan_status request
            #[serde(rename = "comm_plan_status_response")]
            CommPlanStatusResponse { id: u64, summary: PlanGraphStatus },

            /// Response to comm_assign_task request
            #[serde(rename = "comm_assign_task_response")]
            CommAssignTaskResponse {
                id: u64,
                task_id: String,
                target_session: String,
            },

            /// Response to comm_task_control request
            #[serde(rename = "comm_task_control_response")]
            CommTaskControlResponse {
                id: u64,
                action: String,
                task_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session: Option<String>,
                status: String,
                summary: PlanGraphStatus,
            },

            /// Response to comm_read_context request
            #[serde(rename = "comm_context_history")]
            CommContextHistory {
                id: u64,
                session_id: String,
                messages: Vec<HistoryMessage>,
            },

            /// Response to comm_spawn request
            #[serde(rename = "comm_spawn_response")]
            CommSpawnResponse {
                id: u64,
                session_id: String,
                new_session_id: String,
            },

            /// Response to comm_list_models request
            #[serde(rename = "comm_list_models_response")]
            CommListModelsResponse {
                id: u64,
                /// The coordinator's currently active model (spawn default when no
                /// override is configured or requested).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                current_model: Option<String>,
                /// The configured `agents.swarm_model` pin, if any.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                configured_swarm_model: Option<String>,
                /// All model routes known to the server (model + provider + auth
                /// method + availability + rough cost estimate).
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                model_routes: Vec<jcode_provider_core::ModelRoute>,
            },

            /// Response to comm_await_members request
            #[serde(rename = "comm_await_members_response")]
            CommAwaitMembersResponse {
                id: u64,
                /// Whether the condition was met (false = timed out)
                completed: bool,
                /// Final status of each watched member
                members: Vec<AwaitedMemberStatus>,
                /// Human-readable summary
                summary: String,
                /// True when the wait was handed off to a detached background watcher.
                /// In that case `members`/`completed` describe the current snapshot, not
                /// a final result; completion is delivered later via notify/wake.
                #[serde(default)]
                background_started: bool,
            },

            /// Response to split request — new session created with cloned conversation
            #[serde(rename = "split_response")]
            SplitResponse {
                id: u64,
                new_session_id: String,
                new_session_name: String,
            },

            /// Response to compact request — context compaction status
            #[serde(rename = "compact_result")]
            CompactResult {
                id: u64,
                /// Human-readable status message
                message: String,
                /// Whether compaction was started successfully
                success: bool,
            },

            /// Response to resume_all_sessions — summary of which sessions were continued.
            #[serde(rename = "resume_all_result")]
            ResumeAllResult {
                id: u64,
                /// Number of live sessions that were continued by this request.
                resumed: usize,
                /// Number of live sessions inspected but skipped (idle/complete/busy).
                skipped: usize,
                /// Friendly names (or short ids) of the sessions that were continued.
                #[serde(default, skip_serializing_if = "Vec::is_empty")]
                resumed_sessions: Vec<String>,
                /// Human-readable summary suitable for direct display.
                message: String,
            },

            /// The `ask_user` tool is waiting for the user to answer these questions.
            #[serde(rename = "ask_user")]
            AskUser {
                request_id: String,
                tool_call_id: String,
                questions: Vec<jcode_message_types::ask_user::AskUserQuestion>,
            },

            /// A tool call waits for this client's approval (see `set_tool_approval`).
            /// Answer with `tool_approval_response`.
            #[serde(rename = "tool_approval")]
            ToolApproval {
                request_id: String,
                tool_call_id: String,
                tool_name: String,
                input: serde_json::Value,
            },

            /// A turn starts on a route with `checks_access`: does the host grant it
            /// full access now? Answer with `tool_approval_response`.
            #[serde(rename = "full_access_check")]
            FullAccessCheck { request_id: String },

            /// Reply to `set_tool_approval`, with the session's persisted planning mode.
            #[serde(rename = "tool_approval_state")]
            ToolApprovalState { id: u64, planning_mode: bool },

            /// The `ask_user` request ended without this client's answer (the call was
            /// interrupted), or an answer arrived for a request that no longer waits.
            #[serde(rename = "ask_user_closed")]
            AskUserClosed {
                request_id: String,
                /// Shown to the user when set.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                error: Option<String>,
            },

            /// A running command is waiting for stdin input from the user
            #[serde(rename = "stdin_request")]
            StdinRequest {
                /// Unique request ID for matching the response
                request_id: String,
                /// The last line(s) of output (the prompt, e.g. "Password: ")
                prompt: String,
                /// Whether the input should be masked (password field)
                #[serde(default)]
                is_password: bool,
                /// Tool call ID this is associated with
                tool_call_id: String,
            },
        }
    };
}
