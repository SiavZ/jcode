// Purpose: Deserialize the remote startup projection including message history and routing metadata.
// Invariants: Keep legacy field defaults and ordered message decoding while omitting heavy auxiliary vectors.
// Outbound module/file tree:
// crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/session/model.rs
// ├── crates/jcode-base/src/session/parallel_messages.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// └── crates/jcode-base/src/session_tests/shared_compaction.rs
use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct RemoteStartupSessionSnapshot {
    pub(super) id: String,
    #[serde(default)]
    pub(super) created_from_phone: bool,
    #[serde(default)]
    pub(super) parent_id: Option<String>,
    #[serde(default)]
    pub(super) title: Option<String>,
    #[serde(default)]
    pub(super) custom_title: Option<String>,
    #[serde(default)]
    pub(super) system_prompt: Option<String>,
    #[serde(default)]
    pub(super) agent_profile: Option<crate::agent_profile::AgentProfile>,
    #[serde(default)]
    pub(super) tool_restriction: Option<crate::agent_profile::ToolNarrowing>,
    pub(super) tool_allowlist: Option<Vec<String>>,
    pub(super) created_at: DateTime<Utc>,
    pub(super) updated_at: DateTime<Utc>,
    #[serde(default, deserialize_with = "parallel_messages::deserialize")]
    pub(super) messages: Vec<StoredMessage>,
    #[serde(default)]
    pub(super) omitted_response_after: BTreeSet<String>,
    #[serde(default)]
    pub(super) compaction: Option<std::sync::Arc<StoredCompactionState>>,
    #[serde(default)]
    pub(super) provider_session_id: Option<String>,
    #[serde(default)]
    pub(super) provider_key: Option<String>,
    #[serde(default)]
    pub(super) model: Option<String>,
    #[serde(default)]
    pub(super) route_api_method: Option<String>,
    #[serde(default)]
    pub(super) allow_account_failover: bool,
    #[serde(default)]
    pub(super) allow_model_fallback: bool,
    #[serde(default)]
    pub(super) reasoning_effort: Option<String>,
    #[serde(default)]
    pub(super) account_pins: BTreeMap<String, AccountPin>,
    #[serde(default)]
    pub(super) account_failover: Option<bool>,
    #[serde(default)]
    pub(super) account_failover_home: BTreeMap<String, AccountPin>,
    #[serde(default)]
    pub(super) context_cap: Option<usize>,
    #[serde(default)]
    pub(super) planning_mode: bool,
    #[serde(default)]
    pub(super) subagent_model: Option<String>,
    #[serde(default)]
    pub(super) agent_model_overrides: AgentModelOverrides,
    #[serde(default)]
    pub(super) improve_mode: Option<SessionImproveMode>,
    #[serde(default)]
    pub(super) autoreview_enabled: Option<bool>,
    #[serde(default)]
    pub(super) autojudge_enabled: Option<bool>,
    #[serde(default)]
    pub(super) is_canary: bool,
    #[serde(default)]
    pub(super) testing_build: Option<String>,
    #[serde(default)]
    pub(super) runtime: Option<String>,
    #[serde(default)]
    pub(super) working_dir: Option<String>,
    #[serde(default)]
    pub(super) original_working_dir: Option<String>,
    #[serde(default)]
    pub(super) short_name: Option<String>,
    #[serde(default)]
    pub(super) status: SessionStatus,
    #[serde(default)]
    pub(super) last_pid: Option<u32>,
    #[serde(default)]
    pub(super) last_active_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub(super) is_debug: bool,
    #[serde(default)]
    pub(super) saved: bool,
    #[serde(default)]
    pub(super) save_label: Option<String>,
}
