// Purpose: Define turn inputs, completion receipts and borrowed connection and swarm state.
// Invariants: Keep task ownership and the publication pin alongside reusable client request IDs.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// └── crates/jcode-app-core/src/server/client_turn_runner.rs
//! Define one connection’s processing ownership and swarm publication references.
use super::*;
pub(super) struct ProcessingMessage {
    pub(super) inline_html: bool,
    pub(super) jarvis_voice: bool,
    pub(super) id: u64,
    pub(super) content: String,
    pub(super) images: Vec<(String, String)>,
    pub(super) system_reminder: Option<String>,
    pub(super) active_skill: Option<String>,
    /// Retry on the next pool account after a usage limit (API clients).
    pub(super) server_failover: bool,
    /// Whether a person typed this prompt; `None` when the sender did not say.
    pub(super) typed: Option<bool>,
}

// A client request ID is not a turn identity: clients can reuse it after cancel.
pub(super) type ProcessingCompletion = (
    u64,
    Result<()>,
    Option<String>,
    tokio::task::Id,
    Option<crate::agent::TurnPublicationPin>,
    bool, // The task already published status under its durable generation.
);

pub(super) struct ProcessingState<'a> {
    pub(super) client_is_processing: &'a mut bool,
    pub(super) message_id: &'a mut Option<u64>,
    pub(super) session_id: &'a mut Option<String>,
    pub(super) task: &'a mut Option<tokio::task::JoinHandle<()>>,
}

pub(super) struct SwarmStatusRefs<'a> {
    pub(super) members: &'a Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub(super) swarms_by_id: &'a Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub(super) event_history: &'a Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    pub(super) event_counter: &'a Arc<std::sync::atomic::AtomicU64>,
    pub(super) event_tx: &'a broadcast::Sender<SwarmEvent>,
}
