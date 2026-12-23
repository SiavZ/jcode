// Purpose: Collect attached session agents and swarm members for server diagnostics and register memory reports.
// Invariants: Release the connection map before waiting for the session registry and count spawned agents only while live.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/debug_server_compaction.rs
// ├── crates/jcode-app-core/src/server/debug_server_memory_efficiency_tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_sessions.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/estimates.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/server/debug_server_state_tests.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/plan.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/server/debug_server_memory_efficiency_tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/estimates.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/server/debug_server_state_tests.rs
// └── scripts/probe_swarm_event_bytes.sh
use super::{
    ClientConnectionInfo, ClientDebugState, DebugJob, FileAccess, FileTouchService, ServerIdentity,
    SessionInterruptQueues, SharedContext, SwarmEvent, SwarmMember, VersionedPlan,
};
use crate::agent::Agent;
use anyhow::Result;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Mutex, RwLock};

use super::SessionAgents;
type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;

#[path = "debug_server_compaction.rs"]
mod compaction;
use compaction::CompactionMemoryTotals;

mod estimates;
mod incident;
mod memory;
#[cfg(test)]
use estimates::estimate_swarm_event_bytes;
use incident::build_server_memory_incident_payload;
use memory::build_server_memory_payload;
#[path = "debug_server_sessions.rs"]
mod session_rows;

fn count_live_spawned_swarm_agents<'a>(
    live_session_ids: &HashSet<String>,
    spawned_session_ids: impl IntoIterator<Item = &'a String>,
) -> usize {
    spawned_session_ids
        .into_iter()
        .filter(|session_id| live_session_ids.contains(*session_id))
        .count()
}

async fn connected_session_snapshot(
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> (
    Vec<(String, Arc<Mutex<Agent>>)>,
    HashMap<String, SwarmMember>,
) {
    // Never hold more than one shared-state lock at a time. Resume transitions
    // use client_connections -> sessions atomically, so a debug snapshot that
    // retained sessions while awaiting client_connections could deadlock them.
    let connected_sessions: HashSet<String> = {
        let connections = client_connections.read().await;
        connections.values().map(|c| c.session_id.clone()).collect()
    };
    let connected_agents = {
        let sessions_guard = sessions.read().await;
        sessions_guard
            .iter()
            .filter(|(session_id, _)| connected_sessions.contains(*session_id))
            .map(|(session_id, agent)| (session_id.clone(), Arc::clone(agent)))
            .collect()
    };
    let members = swarm_members.read().await.clone();
    (connected_agents, members)
}

mod commands;
pub(super) use commands::maybe_handle_server_state_command;

#[cfg(test)]
#[path = "debug_server_state_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "debug_server_memory_efficiency_tests.rs"]
mod efficiency_tests;
