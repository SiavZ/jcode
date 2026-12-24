// Purpose: Record how a session ended once its last client is gone, at once or when a stuck agent lets go.
// Invariants: Never wait for an agent or save one under the connections lock, and leave a session that has a new client alone.
use super::*;
use crate::agent::Agent;

/// How long a stuck agent may take to let go before its close goes unrecorded.
pub(super) const STUCK_AGENT_PATIENCE: Duration = Duration::from_secs(2);

/// [`finish_agent`] for an agent that was busy at the disconnect. No server
/// lock is held during the wait.
pub(super) async fn finish_stuck_agent(
    agent: Arc<tokio::sync::Mutex<Agent>>,
    session_id: String,
    disposition: DisconnectDisposition,
    server_reloading: bool,
    sessions: SessionAgents,
    client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
) {
    let free = tokio::time::timeout(STUCK_AGENT_PATIENCE, agent.lock()).await;
    // Everyone else reserves the session first. An attach waits for the save.
    drop(free);
    let _reserved = sessions.reserve(&session_id).await;
    if client_connections
        .read()
        .await
        .values()
        .any(|info| info.session_id == session_id)
    {
        return;
    }
    match agent.try_lock() {
        Ok(agent) => finish_agent(agent, &session_id, disposition, server_reloading),
        Err(_) => crate::logging::warn(&format!(
            "Session {session_id} cleanup timed out waiting for agent lock (stuck task); skipping graceful shutdown"
        )),
    }
}

pub(super) fn finish_agent(
    mut agent: tokio::sync::MutexGuard<'_, Agent>,
    session_id: &str,
    disposition: DisconnectDisposition,
    server_reloading: bool,
) {
    // Concurrency telemetry delivery blocks (bounded at
    // ~800ms) and is pure reporting. Finishing it inline held
    // the server-wide connections lock for ~250ms on every
    // disconnect, stalling the next client's attach. Detach
    // the guard and finish it on a blocking worker instead.
    if let Some(mut concurrency) = agent.take_concurrency_session() {
        tokio::task::spawn_blocking(move || concurrency.finish());
    }
    match disposition {
        DisconnectDisposition::Closed => {
            agent.mark_closed();
        }
        DisconnectDisposition::Reloading => {
            agent.mark_crashed(Some("Server reload interrupted processing".to_string()));
        }
        DisconnectDisposition::Crashed => {
            agent.mark_crashed(Some("Client disconnected while processing".to_string()));
        }
    }

    let memory_enabled = agent.memory_enabled();
    let transcript = if memory_enabled && !server_reloading {
        Some(agent.build_transcript_for_extraction())
    } else {
        None
    };
    let sid = session_id.to_string();
    let working_dir = agent.working_dir().map(|dir| dir.to_string());
    drop(agent);
    let event = match disposition {
        DisconnectDisposition::Closed => crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
            "session_closed",
            "client_disconnected",
        ),
        DisconnectDisposition::Crashed => crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
            "session_crashed",
            "client_disconnected_while_processing",
        ),
        DisconnectDisposition::Reloading => crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
            "session_reloading",
            "server_reload_disconnect",
        ),
    }
    .with_session_id(sid.clone())
    .force_attribution();
    crate::runtime_memory_log::emit_event(event);
    if let Some(transcript) = transcript {
        crate::memory_agent::trigger_final_extraction_with_dir(transcript, sid, working_dir);
    }
}
