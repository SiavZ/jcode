// Purpose: Supply routing, session preferences, account selection and user replies to Request.
// Invariants: Retain the route compatibility alias, explicit account scopes and optional approval fields.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/settings_requests.rs
// ├── crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
macro_rules! settings_requests {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            /// Cycle the active model (direction: 1 for next, -1 for previous)
            #[serde(rename = "cycle_model")]
            CycleModel {
                id: u64,
                #[serde(default = "default_model_direction")]
                direction: i8,
            },

            #[serde(rename = "refresh_models")]
            RefreshModels { id: u64 },

            /// Set the active model by name.
            ///
            /// A legacy/desktop compatibility shape (`{"type":"set_route","model":...}`)
            /// is also accepted, but it is normalized into this variant inside
            /// [`crate::decode_request`] rather than via a serde `alias`. A serde alias
            /// would make this variant *also* answer to the `set_route` tag, and serde's
            /// internally-tagged enums pick the first matching variant by tag (not by
            /// fields), so it would shadow the structured [`Request::SetRoute`] variant
            /// below and make every structured route switch fail with
            /// `missing field \`model\``.
            #[serde(rename = "set_model")]
            SetModel { id: u64, model: String },

            /// Set a session context budget override. Null or zero clears the override.
            #[serde(rename = "set_context_cap")]
            SetContextCap {
                id: u64,
                session_id: String,
                max_context_tokens: Option<usize>,
            },

            /// Set the active model by structured route identity.
            #[serde(rename = "set_route")]
            SetRoute {
                id: u64,
                selection: jcode_provider_core::RouteSelection,
                /// Automatic retries must revalidate the server's current account pool.
                #[serde(default, skip_serializing_if = "is_false")]
                automatic_failover: bool,
            },

            /// Set or clear the session-scoped subagent model preference.
            #[serde(rename = "set_subagent_model")]
            SetSubagentModel {
                id: u64,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
            },

            /// Set routing for a worker role. None clears to the global default.
            /// With `global`, the server updates its own configuration instead of the
            /// session, so remote clients never write a default only they can see.
            #[serde(rename = "set_agent_model")]
            SetAgentModel {
                id: u64,
                target: String,
                #[serde(default)]
                model: Option<String>,
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                global: bool,
            },

            /// Launch a subagent immediately in the active session.
            #[serde(rename = "run_subagent")]
            RunSubagent {
                id: u64,
                prompt: String,
                subagent_type: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                session_id: Option<String>,
            },

            /// Set reasoning effort for providers that expose it (OpenAI: none|minimal|low|medium|high|xhigh|max; Anthropic: none|low|medium|high|xhigh|max; DeepSeek: none|low|medium|high|max)
            #[serde(rename = "set_reasoning_effort")]
            SetReasoningEffort {
                id: u64,
                effort: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session_id: Option<String>,
            },

            /// Set service tier for OpenAI models (priority|fast|flex|off)
            #[serde(rename = "set_service_tier")]
            SetServiceTier { id: u64, service_tier: String },

            /// Set connection transport for OpenAI models (auto|https|websocket)
            #[serde(rename = "set_transport")]
            SetTransport { id: u64, transport: String },

            /// Non-presentation command executed against the attached live runtime.
            #[serde(rename = "runtime_command")]
            RuntimeCommand {
                id: u64,
                command: String,
                #[serde(default)]
                args: Vec<String>,
            },

            /// Set Copilot premium request conservation mode (0=normal, 1=one-per-session, 2=zero)
            #[serde(rename = "set_premium_mode")]
            SetPremiumMode { id: u64, mode: u8 },

            /// Toggle a runtime feature for this session
            #[serde(rename = "set_feature")]
            SetFeature {
                id: u64,
                feature: FeatureToggle,
                enabled: bool,
            },

            /// Persist and enforce planning mode for the authenticated attached session.
            #[serde(rename = "set_planning_mode")]
            SetPlanningMode { id: u64, enabled: bool },

            /// Set the compaction mode for this session
            #[serde(rename = "set_compaction_mode")]
            SetCompactionMode {
                id: u64,
                mode: jcode_config_types::CompactionMode,
            },

            /// Set or clear the active session's custom display title.
            #[serde(rename = "rename_session")]
            RenameSession {
                id: u64,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                title: Option<String>,
            },

            /// Replace the active session's process-local environment overlay.
            #[serde(rename = "set_session_env")]
            SetSessionEnv {
                id: u64,
                env: std::collections::HashMap<String, String>,
            },

            /// Bookmark (`saved: true`, optional label) or unbookmark the active
            /// session. Routed through the daemon so its in-memory session, which
            /// owns later writes, does not overwrite the flag.
            #[serde(rename = "set_session_saved")]
            SetSessionSaved {
                id: u64,
                saved: bool,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                label: Option<String>,
            },

            /// Write the active session to disk now, even before its first message.
            /// Out-of-process tools such as `jcode cloud move` read the session file,
            /// so a fresh session must exist on disk with its model and account.
            #[serde(rename = "persist_session")]
            PersistSession { id: u64 },

            /// Split the current session — clone conversation into a new session
            #[serde(rename = "split")]
            Split {
                id: u64,
                /// Feedback splits resolve their role on the server, never the client.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                feedback_role: Option<String>,
            },

            /// Transfer the current session into a compacted handoff session
            #[serde(rename = "transfer")]
            Transfer { id: u64 },

            /// Trigger manual context compaction
            #[serde(rename = "compact")]
            Compact {
                id: u64,
                /// `/compact <instructions>` text the summary should prioritise. Send
                /// only to servers advertising [`crate::COMPACT_FOCUS_CAPABILITY`];
                /// older servers ignore the field.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                focus: Option<String>,
            },

            /// Trigger immediate memory extraction for the current session
            #[serde(rename = "trigger_memory_extraction")]
            TriggerMemoryExtraction { id: u64 },

            /// Notify server that auth credentials changed (e.g., after login)
            #[serde(rename = "notify_auth_changed")]
            NotifyAuthChanged {
                id: u64,
                /// Optional runtime provider identity whose credentials changed. Older
                /// clients omit this and get the legacy generic refresh behavior.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                provider: Option<String>,
                /// Typed auth lifecycle event for new clients. The legacy `provider`
                /// string is retained for old clients, while this payload gives the
                /// server enough context to activate the intended runtime/catalog
                /// profile deterministically.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                auth: Option<AuthChanged>,
                /// First-run onboarding may ask the server to choose the strongest
                /// available route across all authenticated providers. Normal re-auth,
                /// account switching, and older clients leave this false.
                #[serde(default, skip_serializing_if = "is_false")]
                prefer_strongest: bool,
            },

            /// Fetch daemon-owned OAuth account usage without acquiring the agent lock.
            #[serde(rename = "account_usage")]
            AccountUsage {
                id: u64,
                #[serde(default, skip_serializing_if = "is_false")]
                recovery: bool,
            },

            /// Switch active Anthropic account label on the server session.
            /// This keeps account overrides and provider credential caches in sync.
            #[serde(rename = "switch_anthropic_account")]
            SwitchAnthropicAccount { id: u64, label: String },

            /// Switch active OpenAI account label on the server session.
            /// This keeps account overrides and provider credential caches in sync.
            #[serde(rename = "switch_openai_account")]
            SwitchOpenAiAccount { id: u64, label: String },

            /// Pin this session to one stored account (`label: None` unpins it so the
            /// session follows the default again). Never changes other sessions.
            #[serde(rename = "set_session_account")]
            SetSessionAccount {
                id: u64,
                /// "claude" | "openai"
                provider: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                label: Option<String>,
            },

            /// Change the stored default account used by new and unpinned sessions.
            #[serde(rename = "set_default_account")]
            SetDefaultAccount {
                id: u64,
                provider: String,
                label: String,
            },

            /// Per-session same-provider account failover toggle. `None` = config default.
            #[serde(rename = "set_account_failover")]
            SetAccountFailover {
                id: u64,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                enabled: Option<bool>,
            },

            /// Conditionally move this session from a replaced OAuth login to its new
            /// identity. The session's pin for `provider` and its failover home are each
            /// migrated only when they exactly equal `{ label, old_identity }`; anything
            /// else (another label, another identity, no pin) is left untouched. Never
            /// changes the stored default, other sessions, or an unrelated pin/home, and
            /// never clears the failover home the way `set_session_account` does.
            #[serde(rename = "replace_session_account_identity")]
            ReplaceSessionAccountIdentity {
                id: u64,
                /// "claude" | "openai"
                provider: String,
                label: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                old_identity: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                new_identity: Option<String>,
            },

            /// Invalidate daemon-local usage and quota cooldown state after a banked reset.
            /// This never redeems a reset or switches accounts. `None` pins the default
            /// account scope, not whichever account is active when the request arrives.
            #[serde(rename = "invalidate_openai_usage")]
            InvalidateOpenAiUsage {
                id: u64,
                account_label: Option<String>,
            },

            /// Invalidate daemon-local usage and quota cooldown state after a Claude
            /// session-limit reset. Like the OpenAI variant it never claims a reset.
            /// `None` pins the default account scope.
            #[serde(rename = "invalidate_anthropic_usage")]
            InvalidateAnthropicUsage {
                id: u64,
                account_label: Option<String>,
            },

            /// Answers to an `ask_user` event. `None` means the user dismissed it.
            #[serde(rename = "ask_user_response")]
            AskUserResponse {
                id: u64,
                request_id: String,
                #[serde(default)]
                answers: Option<Vec<jcode_message_types::ask_user::AskUserAnswer>>,
            },

            /// Route approval of gated tool calls in this session to this client,
            /// which answers `tool_approval` events. Off when the client disconnects.
            #[serde(rename = "set_tool_approval")]
            SetToolApproval {
                id: u64,
                enabled: bool,
                /// The host grants full access for this prompt.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                full_access: bool,
                /// Without `full_access`: send `full_access_check` when a turn starts.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                checks_access: bool,
            },

            /// Answer to a `tool_approval` or `full_access_check` event.
            #[serde(rename = "tool_approval_response")]
            ToolApprovalResponse {
                id: u64,
                request_id: String,
                allow: bool,
                /// The client cannot answer (its handler failed, or the turn is not
                /// its own): the session's own permission policy decides instead.
                /// Older daemons ignore it and read `allow: false`.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                defer: bool,
            },

            /// Send stdin input to a running command that requested it
            #[serde(rename = "stdin_response")]
            StdinResponse {
                id: u64,
                /// Matches the request_id from StdinRequest
                request_id: String,
                /// The user's input (line of text)
                input: String,
            },
        }
    };
}
