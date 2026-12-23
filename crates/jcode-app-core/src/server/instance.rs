// Purpose: Hold provider, session, client, swarm and gateway state for one server.
// Invariants: Keep mutable state scoped to the owning server and share handles with its runtime tasks.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/ambient_runner.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/gateway.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// └── crates/jcode-app-core/src/server/memory_monitor.rs
use super::*;

/// Server state
pub struct Server {
    pub(super) provider: Arc<dyn Provider>,
    pub(super) socket_path: PathBuf,
    pub(super) debug_socket_path: PathBuf,
    pub(super) gateway_config_override: Option<crate::gateway::GatewayConfig>,
    /// Server identity for multi-server support
    pub(super) identity: ServerIdentity,
    /// Broadcast channel for streaming events to all subscribers
    pub(super) event_tx: broadcast::Sender<ServerEvent>,
    /// Active sessions (session_id -> Agent)
    pub(super) sessions: SessionAgents,
    /// Current processing state
    pub(super) is_processing: Arc<RwLock<bool>>,
    /// Session ID for the default session
    pub(super) session_id: Arc<RwLock<String>>,
    /// Number of connected clients
    pub(super) client_count: Arc<RwLock<usize>>,
    /// Connected client mapping (client_id -> session_id)
    pub(super) client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    /// File-touch tracking service (forward path index + reverse session index)
    pub(super) file_touch: FileTouchService,
    /// Shared ownership of core swarm coordination state.
    pub(super) swarm_state: SwarmState,
    /// Shared context by swarm (swarm_id -> key -> SharedContext)
    pub(super) shared_context: Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    /// Active and available TUI debug channels (request_id, command)
    pub(super) client_debug_state: Arc<RwLock<ClientDebugState>>,
    /// Channel to receive client debug responses from TUI (request_id, response)
    pub(super) client_debug_response_tx: broadcast::Sender<(u64, String)>,
    /// Background debug jobs (async debug commands)
    pub(super) debug_jobs: Arc<RwLock<HashMap<String, DebugJob>>>,
    /// Channel subscriptions (swarm_id -> channel -> session_ids)
    pub(super) channel_subscriptions: ChannelSubscriptions,
    /// Reverse index for channel subscriptions: session_id -> swarm_id -> channels
    pub(super) channel_subscriptions_by_session: ChannelSubscriptions,
    /// Event history for real-time event subscription (ring buffer)
    pub(super) event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    /// Counter for event IDs
    pub(super) event_counter: Arc<std::sync::atomic::AtomicU64>,
    /// Broadcast channel for swarm event subscriptions (debug socket subscribers)
    pub(super) swarm_event_tx: broadcast::Sender<SwarmEvent>,
    /// Shared delivery loop, including direct tasks while ambient is disabled.
    pub(super) ambient_runner: Option<AmbientRunnerHandle>,
    /// Shared MCP server pool (processes shared across sessions), initialized lazily.
    pub(super) mcp_pool: Arc<OnceCell<Arc<crate::mcp::SharedMcpPool>>>,
    /// Graceful shutdown signals by session_id (stored outside agent mutex so they
    /// can be signaled without locking the agent during active tool execution)
    pub(super) shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    /// Soft interrupt queues by session_id (stored outside agent mutex so swarm/debug
    /// notifications can be enqueued while an agent is actively processing)
    pub(super) soft_interrupt_queues: SessionInterruptQueues,
    /// Persisted communicate await_members wait registry.
    pub(super) await_members_runtime: AwaitMembersRuntime,
    /// Persisted dedupe registry for mutating swarm coordinator operations.
    pub(super) swarm_mutation_runtime: SwarmMutationRuntime,
}
