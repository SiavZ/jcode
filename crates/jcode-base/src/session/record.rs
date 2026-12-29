// Purpose: Define the serialized session record and its transient persistence and provider caches.
// Invariants: Keep transient caches out of snapshots, default omitted legacy fields and rebuild provider history after deserialization.
// Outbound module/file tree:
// crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/model.rs
// ├── crates/jcode-base/src/session/parallel_messages.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/record.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// ├── crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests/access.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/session/rewind.rs
// ├── crates/jcode-base/src/session_redaction.rs
// ├── crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests/response_receipts.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests/tool_receipts.rs
// └── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
use super::*;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    /// Set before the first snapshot, never changed by journal updates.
    /// Even without visible messages the phone needs this session's metadata.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created_from_phone: bool,
    pub parent_id: Option<String>,
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(deserialize_with = "parallel_messages::deserialize")]
    pub messages: Vec<StoredMessage>,
    /// Last stored row retained as context when a transcript was copied or rewound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_through: Option<String>,
    /// Full assembled system prompt replacement, including an intentionally empty prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// Selected agent instructions, snapshotted at selection rather than read on resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_profile: Option<crate::agent_profile::AgentProfile>,
    /// Tool narrowing from the profile a swarm worker was spawned with. Kept on
    /// resume and fork so a revived worker cannot regain tools it was denied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_restriction: Option<crate::agent_profile::ToolNarrowing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_allowlist: Option<Vec<String>>,
    /// Durable logical input turn identity for per-route usage deduplication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_usage_turn_id: Option<String>,
    /// IDs of messages followed by an accepted response with no history row.
    /// Use IDs, not positions, so rewinds and replacements cannot move a gap.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) omitted_response_after: BTreeSet<String>,
    /// Persisted compacted-view state so reload/resume can continue using the
    /// active summary + recent tail instead of re-sending the full transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Shared with persistence metadata and session clones. Mutation must use
    /// Arc::make_mut so exported/redacted or forked views remain isolated.
    pub compaction: Option<std::sync::Arc<StoredCompactionState>>,
    /// Provider-specific session ID (e.g., Claude Code CLI session for resume)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_session_id: Option<String>,
    /// Stable provider/profile key for session-source filtering (e.g. "openai",
    /// "opencode", "opencode-go").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_key: Option<String>,
    /// Model identifier for this session (e.g., "gpt-5.2-codex")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// API method/runtime route used to select this model (e.g. "openrouter",
    /// "openai-compatible:nvidia-nim", "openai-api").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_api_method: Option<String>,
    /// Digest of the selected gateway transport and endpoint, independent of login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_binding: Option<String>,
    /// This relay route is an automatic pool source, not a manual account pin.
    /// A label alone (including in older snapshots) never grants permission.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_account_failover: bool,
    /// A first-run model default, independent of consent to change accounts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_model_fallback: bool,
    /// Provider reasoning/thinking effort for this session (e.g., OpenAI low|medium|high|xhigh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Per-provider account pins for this session ("claude" | "openai" -> pin).
    /// Empty means the session follows the default account.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub account_pins: BTreeMap<String, AccountPin>,
    /// Per-session same-provider account failover toggle. `None` = config default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_failover: Option<bool>,
    /// Preferred pin to return to after an automatic failover move.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub account_failover_home: BTreeMap<String, AccountPin>,
    /// Per-session context ceiling. Missing values follow the global cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_cap: Option<usize>,
    /// Restrict this session and its descendants to planning tools.
    #[serde(default)]
    pub planning_mode: bool,
    /// Optional fixed model to use for subagents launched from this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// Session worker routing. Missing keys follow saved global defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_model_overrides: AgentModelOverrides,
    /// Last requested `/improve` mode for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub improve_mode: Option<SessionImproveMode>,
    /// Whether automatic end-of-turn review is enabled for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autoreview_enabled: Option<bool>,
    /// Whether automatic end-of-turn judging is enabled for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autojudge_enabled: Option<bool>,
    /// Whether this session is a canary session (testing new builds)
    #[serde(default)]
    pub is_canary: bool,
    /// Build hash this session is testing (if canary)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testing_build: Option<String>,
    /// Execution runtime this session was created under, e.g. "serverless".
    /// Lets the resume list mark sessions that ran outside the local machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// Working directory (for self-dev detection)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// First session directory, retained when the session moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_working_dir: Option<String>,
    /// Memorable short name (e.g., "fox", "oak")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// Session exit status - why it ended (if not active)
    #[serde(default)]
    pub status: SessionStatus,
    /// PID of the process that last owned this session (for crash detection)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pid: Option<u32>,
    /// Last time the session was marked active
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<DateTime<Utc>>,
    /// Whether this is a debug/test session (created via debug socket)
    #[serde(default)]
    pub is_debug: bool,
    /// Whether this session has been saved/bookmarked by the user
    #[serde(default)]
    pub saved: bool,
    /// Optional user-provided label for saved sessions
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_label: Option<String>,
    /// Environment snapshots for post-mortem debugging
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_snapshots: Vec<EnvSnapshot>,
    /// Memory injection events (for replay visualization)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_injections: Vec<StoredMemoryInjection>,
    /// Non-conversation UI/state events persisted for higher-fidelity replay.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replay_events: Vec<StoredReplayEvent>,
    /// Migration epoch of the machine move that delivered this copy
    /// (`jcode cloud move` / `return`). Zero for sessions that never moved.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub migration_epoch: u64,
    #[serde(skip)]
    pub(super) persist_state: SessionPersistState,
    /// Set by the gateway, never by the transcript or client.
    #[serde(skip)]
    pub(super) externally_stored: bool,
    #[serde(skip)]
    pub(super) provider_messages_cache: Vec<Message>,
    #[serde(skip)]
    pub(super) provider_message_prefix_hashes_cache: Vec<u64>,
    #[serde(skip)]
    pub(super) provider_messages_cache_len: usize,
    // Handoffs can request inference immediately, before any append invalidates
    // the empty, non-serialized message and prefix-hash caches.
    #[serde(skip, default = "uncached_provider_messages")]
    pub(super) provider_messages_cache_mode: PersistVectorMode,
    #[serde(skip)]
    pub(super) memory_profile_cache: SessionMemoryProfileCache,
    #[serde(skip)]
    pub(super) memory_profile_dirty: bool,
}

fn uncached_provider_messages() -> PersistVectorMode {
    PersistVectorMode::Full
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}
