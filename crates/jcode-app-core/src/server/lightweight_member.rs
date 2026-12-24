// Purpose: Bind one-shot handlers to daemon state, register persisted headless members and checkpoint reports.
// Invariants: Do not synthesize unknown sessions or replace live members, and release map guards before persistence.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/lightweight_member_tests.rs
// ├── crates/jcode-app-core/src/server/lightweight_messaging.rs
// └── crates/jcode-app-core/src/server/lightweight_work.rs
use super::*;

/// Ensure a session referenced by a lightweight Comm* request has a
/// SwarmMember entry. Headless `jcode run` sessions are in-process agents
/// whose session_id was never registered on the server (no Subscribe ever
/// happened), so every swarm lookup returns "Not in a swarm" (#1748).
/// Auto-registering here makes the swarm tool work for any lightweight
/// client without changing the transport or requiring a Subscribe frame.
pub(super) async fn ensure_lightweight_swarm_member(
    session_id: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    if !crate::config::config().features.swarm {
        return;
    }

    // Fast path: already registered (the normal TUI/attached case).
    if swarm_members.read().await.contains_key(session_id) {
        return;
    }

    // A session hosted by this server owns its membership through
    // Subscribe. If it has none, that is deliberate (for example swarm was
    // disabled for it), so do not grant membership behind its back.
    if sessions.read().await.contains_key(session_id) {
        return;
    }

    // Only register sessions that really exist on disk. A headless `jcode
    // run` saves its session before the first turn, so its stub is present
    // by the time any tool runs. Unknown ids (typos, stale ids, arbitrary
    // strings) keep the historical "Not in a swarm" answer instead of
    // minting a phantom member.
    //
    // Recover the caller's working directory from that stub too. Do NOT use
    // the request's working_dir: CommSpawn's is the WORKER's directory, not
    // the caller's: caching it on the caller would make subsequent spawns
    // without an override inherit the wrong project.
    let Ok(stub) =
        crate::server::run_blocking_io(|| crate::session::Session::load_startup_stub(session_id))
    else {
        return;
    };
    let working_dir = stub.working_dir.map(PathBuf::from);

    let swarm_id = crate::server::util::swarm_id_for_session(session_id);
    let now = std::time::Instant::now();

    // Create a dedicated event channel for the member with a lifecycle-owned
    // drain task, mirroring create_headless_session's pattern: the channel
    // stays open for as long as the member exists in swarm_members. Without
    // the drain task, dropping the receiver would close the channel
    // immediately, and a shared-swarm root replacement would treat the
    // still-running coordinator as unreachable (review: "Live coordinator
    // gets replaced"). When the member is removed (comm stop / daemon
    // shutdown), dropping the last sender closes the channel and the drain
    // task exits naturally.
    //
    // KNOWN LIMITATION (design follow-up): the drain task keeps the channel
    // open after the headless caller exits, so the member stays "ready". In
    // a shared swarm (JCODE_SWARM_ID), a later root's spawn may defer to
    // the exited coordinator. The proper fix requires a session-exit hook
    // (mark/remove the auto-registered member when the in-process `jcode run`
    // session reaches its terminal state): connection close is NOT a valid
    // proxy (it only proves one request finished, not that the session
    // exited). Tracked as a follow-up; the single-caller case (the primary
    // use case: headless run + swarm spawn) works correctly.
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
    tokio::spawn(async move {
        while member_event_rx.recv().await.is_some() {
            // Drain events to keep the channel alive
        }
    });

    let mut members = swarm_members.write().await;
    // Re-check under the write lock: another request may have registered
    // this session while we were waiting.
    if members.contains_key(session_id) {
        return;
    }
    members.insert(
        session_id.to_string(),
        SwarmMember {
            session_id: session_id.to_string(),
            event_tx: member_event_tx,
            event_txs: HashMap::new(),
            working_dir: working_dir.clone(),
            swarm_id: swarm_id.clone(),
            swarm_enabled: true,
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: None,
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: now,
            last_status_change: now,
            is_headless: true,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
    );
    drop(members);

    if let Some(swarm_id) = swarm_id {
        let mut swarms = swarms_by_id.write().await;
        swarms
            .entry(swarm_id)
            .or_insert_with(HashSet::new)
            .insert(session_id.to_string());
    }

    crate::logging::event_info(
        "SWARM_LIFECYCLE",
        vec![
            ("phase", "lightweight_member_registered".to_string()),
            ("session_id", session_id.to_string()),
            ("working_dir_recovered", working_dir.is_some().to_string()),
        ],
    );
}

pub(in crate::server) struct LightweightControlContext<'a> {
    pub(in crate::server) sessions: &'a SessionAgents,
    pub(in crate::server) global_session_id: &'a Arc<RwLock<String>>,
    pub(in crate::server) provider_template: &'a Arc<dyn Provider>,
    pub(in crate::server) swarm_members: &'a Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub(in crate::server) swarms_by_id: &'a Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub(in crate::server) shared_context:
        &'a Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    pub(in crate::server) swarm_plans: &'a Arc<RwLock<HashMap<String, VersionedPlan>>>,
    pub(in crate::server) swarm_coordinators: &'a Arc<RwLock<HashMap<String, String>>>,
    pub(in crate::server) file_touch: &'a FileTouchService,
    pub(in crate::server) channel_subscriptions: &'a ChannelSubscriptions,
    pub(in crate::server) channel_subscriptions_by_session: &'a ChannelSubscriptions,
    pub(in crate::server) client_connections:
        &'a Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    pub(in crate::server) event_history: &'a Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    pub(in crate::server) event_counter: &'a Arc<std::sync::atomic::AtomicU64>,
    pub(in crate::server) swarm_event_tx: &'a broadcast::Sender<SwarmEvent>,
    pub(in crate::server) mcp_pool: &'a Arc<crate::mcp::SharedMcpPool>,
    pub(in crate::server) soft_interrupt_queues: &'a SessionInterruptQueues,
    pub(in crate::server) await_members_runtime: &'a AwaitMembersRuntime,
    pub(in crate::server) swarm_mutation_runtime: &'a SwarmMutationRuntime,
}

/// Checkpoint a reported lifecycle change before acknowledging the report.
/// Standalone resumed agents update these maps through a lightweight request,
/// without a server-owned turn completion to persist the new status for them.
pub(in crate::server) async fn persist_reported_member_swarm(
    session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
) {
    let swarm_id = {
        let members = swarm_members.read().await;
        members
            .get(session_id)
            .and_then(|member| member.swarm_id.clone())
    };
    if let Some(swarm_id) = swarm_id {
        let swarm_state = crate::server::SwarmState {
            members: Arc::clone(swarm_members),
            swarms_by_id: Arc::clone(swarms_by_id),
            plans: Arc::clone(swarm_plans),
            coordinators: Arc::clone(swarm_coordinators),
        };
        crate::server::persist_swarm_state_for(&swarm_id, &swarm_state).await;
    }
}
