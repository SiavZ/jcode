// Purpose: Supply agent registration, communication, assignment, planning and wait controls to Request.
// Invariants: Retain optional spawn and task fields and the true defaults for background waits, notifications and wakeups.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/agent_requests.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
macro_rules! agent_requests {
    ($next:ident $($prior:tt)*) => {
        $next! {
            $($prior)*
            // === Agent-to-agent communication ===
            /// Register as an external agent
            #[serde(rename = "agent_register")]
            AgentRegister {
                id: u64,
                agent_name: String,
                capabilities: Vec<String>,
            },

            /// Send a task to jcode agent
            #[serde(rename = "agent_task")]
            AgentTask {
                id: u64,
                from_agent: String,
                task: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                context: Option<serde_json::Value>,
                /// Whether to wait for completion or return immediately
                #[serde(default)]
                async_: bool,
            },

            /// Query jcode agent's capabilities
            #[serde(rename = "agent_capabilities")]
            AgentCapabilities { id: u64 },

            /// Get conversation context (for handoff between agents)
            #[serde(rename = "agent_context")]
            AgentContext { id: u64 },

            // === Agent communication ===
            /// Share context with other agents
            #[serde(rename = "comm_share")]
            CommShare {
                id: u64,
                session_id: String,
                key: String,
                value: String,
                #[serde(default)]
                append: bool,
            },

            /// Read shared context from other agents
            #[serde(rename = "comm_read")]
            CommRead {
                id: u64,
                session_id: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                key: Option<String>,
            },

            /// Send a message to other agents
            #[serde(rename = "comm_message")]
            CommMessage {
                id: u64,
                from_session: String,
                message: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                to_session: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                channel: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                delivery: Option<CommDeliveryMode>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                wake: Option<bool>,
                /// Sender-provided one-line summary. Receiving UIs render long
                /// message bodies collapsed to this with an expand control.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tldr: Option<String>,
                /// Cross-swarm target: a swarm label or swarm id other than the
                /// sender's own. When set, the message is a cross-swarm DM delivered
                /// to `to_session` inside that swarm, or to its coordinator when
                /// `to_session` is omitted. Channels and broadcasts never cross swarms.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                to_swarm: Option<String>,
                /// Refuse an untargeted send (no `to_session`, `channel`, or
                /// `to_swarm`) unless the sender is the swarm coordinator, so a worker
                /// that forgets `to_session` gets an error instead of broadcasting.
                #[serde(default, skip_serializing_if = "std::ops::Not::not")]
                require_target: bool,
            },

            /// List every live swarm (id, label, coordinator, member count) so agents
            /// can discover cross-swarm DM targets.
            #[serde(rename = "comm_list_swarms")]
            CommListSwarms { id: u64, session_id: String },

            /// Set (or clear, with an empty label) the human-readable label of the
            /// caller's swarm. Labels are unique across swarms.
            #[serde(rename = "comm_set_swarm_label")]
            CommSetSwarmLabel {
                id: u64,
                session_id: String,
                label: String,
            },

            /// List agents and their activity
            #[serde(rename = "comm_list")]
            CommList { id: u64, session_id: String },

            /// List swarm channels and subscriber counts
            #[serde(rename = "comm_list_channels")]
            CommListChannels { id: u64, session_id: String },

            /// List members subscribed to a swarm channel
            #[serde(rename = "comm_channel_members")]
            CommChannelMembers {
                id: u64,
                session_id: String,
                channel: String,
            },

            /// Propose a swarm plan update
            #[serde(rename = "comm_propose_plan")]
            CommProposePlan {
                id: u64,
                session_id: String,
                items: Vec<PlanItem>,
            },

            /// Approve a plan proposal (coordinator only)
            #[serde(rename = "comm_approve_plan")]
            CommApprovePlan {
                id: u64,
                session_id: String,
                proposer_session: String,
            },

            /// Reject a plan proposal (coordinator only)
            #[serde(rename = "comm_reject_plan")]
            CommRejectPlan {
                id: u64,
                session_id: String,
                proposer_session: String,
                #[serde(skip_serializing_if = "Option::is_none")]
                reason: Option<String>,
            },

            /// Spawn a new agent session (coordinator only)
            #[serde(rename = "comm_spawn")]
            CommSpawn {
                id: u64,
                session_id: String,
                /// Exact coordinator todo lane to seed before the worker starts.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                lane_id: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                working_dir: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                initial_message: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                request_nonce: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                spawn_mode: Option<String>,
                /// Optional per-spawn model override. Takes precedence over
                /// `agents.swarm_model` config. Supports explicit auth-route prefixes
                /// (e.g. `openai-api:gpt-5.5`) and the `inherit`/`coordinator`
                /// sentinels to force coordinator inheritance past a config pin.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
                /// Optional reasoning effort for the spawned agent (e.g. `none`,
                /// `low`, `medium`, `high`, `xhigh`, `max`). Unset = provider default.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                effort: Option<String>,
                /// Optional short human-readable label for the spawned agent shown in
                /// swarm UI (gallery chips, member lists). Overrides the task label
                /// otherwise derived from the first line of `initial_message`.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                label: Option<String>,
                /// Optional agent definition or legacy profile, resolved from the
                /// coordinator's directory. Its body becomes the worker's persona.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                agent: Option<String>,
            },

            /// List models/routes available for spawning swarm agents
            #[serde(rename = "comm_list_models")]
            CommListModels { id: u64, session_id: String },

            /// Stop/destroy an agent session (coordinator only)
            #[serde(rename = "comm_stop")]
            CommStop {
                id: u64,
                session_id: String,
                target_session: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                force: Option<bool>,
            },

            /// Assign a role to an agent (coordinator only)
            #[serde(rename = "comm_assign_role")]
            CommAssignRole {
                id: u64,
                session_id: String,
                target_session: String,
                role: String,
            },

            /// Get a summary of an agent's recent tool calls
            #[serde(rename = "comm_summary")]
            CommSummary {
                id: u64,
                session_id: String,
                target_session: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                limit: Option<usize>,
            },

            /// Get a lightweight status snapshot for an agent, even while it is busy
            #[serde(rename = "comm_status")]
            CommStatus {
                id: u64,
                session_id: String,
                target_session: String,
            },

            /// Submit a structured swarm completion/progress report for this session
            #[serde(rename = "comm_report")]
            CommReport {
                id: u64,
                session_id: String,
                /// Completion status to record for this member. Defaults to ready.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                status: Option<String>,
                /// Main report body.
                message: String,
                /// Optional validation/testing summary.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                validation: Option<String>,
                /// Optional blockers/follow-up summary.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                follow_up: Option<String>,
                /// Reporter-provided one-line summary. Receiving UIs render long
                /// report bodies collapsed to this with an expand control.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                tldr: Option<String>,
            },

            /// Read another agent's full conversation context
            #[serde(rename = "comm_read_context")]
            CommReadContext {
                id: u64,
                session_id: String,
                target_session: String,
            },

            /// Attach/resync this session with the swarm plan
            #[serde(rename = "comm_resync_plan")]
            CommResyncPlan { id: u64, session_id: String },

            /// Get a lightweight summary of the current swarm plan graph
            #[serde(rename = "comm_plan_status")]
            CommPlanStatus { id: u64, session_id: String },

            /// Assign a task from the plan to a specific agent (coordinator only)
            #[serde(rename = "comm_assign_task")]
            CommAssignTask {
                id: u64,
                session_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                task_id: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                message: Option<String>,
            },

            /// Assign the next runnable unassigned task from the plan (coordinator only)
            #[serde(rename = "comm_assign_next")]
            CommAssignNext {
                id: u64,
                session_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                working_dir: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                prefer_spawn: Option<bool>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                spawn_if_needed: Option<bool>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                message: Option<String>,
                /// Optional model override for workers spawned by this assignment
                /// (same semantics as CommSpawn::model).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                model: Option<String>,
                /// Optional reasoning effort for workers spawned by this assignment
                /// (same semantics as CommSpawn::effort).
                #[serde(default, skip_serializing_if = "Option::is_none")]
                effort: Option<String>,
            },

            /// Control an existing assigned task lifecycle (coordinator only)
            #[serde(rename = "comm_task_control")]
            CommTaskControl {
                id: u64,
                session_id: String,
                action: String,
                task_id: String,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                target_session: Option<String>,
                #[serde(default, skip_serializing_if = "Option::is_none")]
                message: Option<String>,
            },

            /// Subscribe to a named channel in the swarm
            #[serde(rename = "comm_subscribe_channel")]
            CommSubscribeChannel {
                id: u64,
                session_id: String,
                channel: String,
            },

            /// Unsubscribe from a named channel in the swarm
            #[serde(rename = "comm_unsubscribe_channel")]
            CommUnsubscribeChannel {
                id: u64,
                session_id: String,
                channel: String,
            },

            /// Wait until specified (or all) swarm members reach a target status
            #[serde(rename = "comm_await_members")]
            CommAwaitMembers {
                id: u64,
                session_id: String,
                /// Statuses that count as "done" (e.g. ["completed", "stopped"])
                target_status: Vec<String>,
                /// Specific session IDs to watch. If empty, watches all non-self members.
                #[serde(default)]
                session_ids: Vec<String>,
                /// Whether to wait for all matching members or wake when any member matches.
                #[serde(default, skip_serializing_if = "Option::is_none")]
                mode: Option<String>,
                /// Timeout in seconds (default 3600 = 1 hour)
                #[serde(default)]
                timeout_secs: Option<u64>,
                /// Run the wait as a detached background watcher instead of blocking the
                /// requesting turn. Defaults to true so the agent stays responsive.
                #[serde(default = "default_true")]
                background: bool,
                /// When backgrounded, surface a notification card on completion.
                #[serde(default = "default_true")]
                notify: bool,
                /// When backgrounded, wake an idle requesting agent with the result (or
                /// soft-interrupt it if busy). Defaults to true.
                #[serde(default = "default_true")]
                wake: bool,
            },
        }
    };
}
