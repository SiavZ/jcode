// Purpose: Track debug client connections, resolve the client or session a debug command targets, inject transcripts and forward voice activity.
// Invariants: Route to a requested connected session first, fall back to the last focused or active client, and treat a session without live clients as a no-op.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::super::{SwarmMember, fanout_session_event};
use crate::protocol::{ServerEvent, TranscriptMode};
use anyhow::Result;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};

#[derive(Default)]
pub(in crate::server) struct ClientDebugState {
    pub(in crate::server) active_id: Option<String>,
    pub(in crate::server) clients: HashMap<String, mpsc::UnboundedSender<(u64, String)>>,
}

#[derive(Clone, Debug)]
pub(in crate::server) struct ClientConnectionInfo {
    pub(in crate::server) client_id: String,
    pub(in crate::server) session_id: String,
    pub(in crate::server) client_instance_id: Option<String>,
    pub(in crate::server) debug_client_id: Option<String>,
    pub(in crate::server) connected_at: Instant,
    pub(in crate::server) last_seen: Instant,
    pub(in crate::server) is_processing: bool,
    pub(in crate::server) current_tool_name: Option<String>,
    /// Terminal-identifying env vars captured from this client (tmux/zellij/
    /// kitty/DISPLAY/...). Used to route spawn/focus hooks to the client's
    /// terminal instead of the long-lived server's stale startup env (#405).
    pub(in crate::server) terminal_env: Vec<(String, String)>,
    pub(in crate::server) supports_user_response: bool,
    /// Set when this client renders `ask_user` dialogs: its input forwarder.
    pub(in crate::server) ask_user_tx:
        Option<mpsc::UnboundedSender<crate::tool::ClientInputRequest>>,
    pub(in crate::server) disconnect_tx: mpsc::UnboundedSender<()>,
}

impl ClientDebugState {
    pub(in crate::server) fn register(
        &mut self,
        client_id: String,
        tx: mpsc::UnboundedSender<(u64, String)>,
    ) {
        self.active_id = Some(client_id.clone());
        self.clients.insert(client_id, tx);
    }

    pub(in crate::server) fn unregister(&mut self, client_id: &str) {
        self.clients.remove(client_id);
        if self.active_id.as_deref() == Some(client_id) {
            self.active_id = self.clients.keys().next().cloned();
        }
    }

    pub(in crate::server) fn active_sender(
        &mut self,
    ) -> Option<(String, mpsc::UnboundedSender<(u64, String)>)> {
        if let Some(active_id) = self.active_id.clone()
            && let Some(tx) = self.clients.get(&active_id)
        {
            return Some((active_id, tx.clone()));
        }
        if let Some((id, tx)) = self.clients.iter().next() {
            let id = id.clone();
            self.active_id = Some(id.clone());
            return Some((id, tx.clone()));
        }
        None
    }

    pub(in crate::server) fn sender_for_id(
        &self,
        client_id: &str,
    ) -> Option<mpsc::UnboundedSender<(u64, String)>> {
        self.clients.get(client_id).cloned()
    }
}

pub(super) async fn resolve_client_debug_sender(
    requested_session: Option<&str>,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
) -> Result<(String, mpsc::UnboundedSender<(u64, String)>)> {
    if let Some(session_id) = requested_session.filter(|value| !value.trim().is_empty()) {
        let active_debug_id = client_debug_state.read().await.active_id.clone();
        let target_debug_id = {
            let connections = client_connections.read().await;
            connections
                .values()
                .filter(|info| info.session_id == session_id)
                .filter_map(|info| {
                    info.debug_client_id.as_ref().map(|debug_client_id| {
                        let is_active =
                            active_debug_id.as_deref() == Some(debug_client_id.as_str());
                        (debug_client_id.clone(), info.last_seen, is_active)
                    })
                })
                .max_by(|left, right| left.1.cmp(&right.1).then_with(|| left.2.cmp(&right.2)))
                .map(|(debug_client_id, _, _)| debug_client_id)
        };

        let Some(debug_client_id) = target_debug_id else {
            anyhow::bail!(
                "Session '{}' does not have a connected TUI client for client: debug commands",
                session_id
            );
        };

        let sender = client_debug_state
            .read()
            .await
            .sender_for_id(&debug_client_id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Session '{}' debug client '{}' is not currently available",
                    session_id,
                    debug_client_id
                )
            })?;

        return Ok((debug_client_id, sender));
    }

    let (client_id, sender) = {
        let mut debug_state = client_debug_state.write().await;
        debug_state
            .active_sender()
            .ok_or_else(|| anyhow::anyhow!("No TUI client connected"))?
    };
    Ok((client_id, sender))
}

pub(super) async fn resolve_transcript_target_session(
    requested_session: Option<String>,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<String> {
    let live_sessions: std::collections::HashSet<String> = swarm_members
        .read()
        .await
        .iter()
        .filter(|(_, member)| !member.is_headless && !member.event_txs.is_empty())
        .map(|(session_id, _)| session_id.clone())
        .collect();

    if let Some(session_id) = requested_session.filter(|value| !value.trim().is_empty()) {
        if !live_sessions.contains(&session_id) {
            anyhow::bail!(
                "Session '{}' does not have a connected TUI client for transcript injection",
                session_id
            );
        }
        return Ok(session_id);
    }

    // Focused-window lookup (compositor IPC) happens client-side: `jcode
    // transcript` resolves it in the user's session and sends `session_id`.
    // The server only knows which session a client last reported focus for.
    if let Ok(Some(session_id)) = crate::client_focus::last_focused_session()
        && live_sessions.contains(&session_id)
    {
        return Ok(session_id);
    }

    let active_debug_id = client_debug_state.read().await.active_id.clone();
    let connections = client_connections.read().await;

    connections
        .values()
        .filter(|info| live_sessions.contains(&info.session_id))
        .max_by(|left, right| {
            left.last_seen
                .cmp(&right.last_seen)
                .then_with(|| {
                    let left_is_active =
                        active_debug_id.as_deref() == left.debug_client_id.as_deref();
                    let right_is_active =
                        active_debug_id.as_deref() == right.debug_client_id.as_deref();
                    left_is_active.cmp(&right_is_active)
                })
        })
        .map(|info| info.session_id.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Transcript target could not be resolved from focused window, last-focused session, or any live TUI client"
            )
        })
}

pub(in crate::server) async fn inject_transcript(
    id: u64,
    text: String,
    mode: TranscriptMode,
    requested_session: Option<String>,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<ServerEvent> {
    let session_id = resolve_transcript_target_session(
        requested_session,
        client_connections,
        client_debug_state,
        swarm_members,
    )
    .await?;

    // Every attached client submits a transcript it receives, so a session
    // open in two windows would send it twice. Deliver to the most recently
    // active attachment only, falling back to fanout when none is known.
    let event = ServerEvent::Transcript { text, mode };
    let newest_connection = client_connections
        .read()
        .await
        .values()
        .filter(|info| info.session_id == session_id)
        .max_by_key(|info| info.last_seen)
        .map(|info| info.client_id.clone());
    let single_target = match newest_connection {
        Some(connection_id) => {
            let members = swarm_members.read().await;
            members
                .get(&session_id)
                .and_then(|member| member.event_txs.get(&connection_id))
                .filter(|tx| !tx.is_closed())
                .cloned()
        }
        None => None,
    };
    let delivered = match single_target {
        Some(tx) if tx.send(event.clone()).is_ok() => true,
        _ => fanout_session_event(swarm_members, &session_id, event).await > 0,
    };

    if !delivered {
        anyhow::bail!("Failed to deliver transcript to session '{}'", session_id);
    }

    Ok(ServerEvent::Done { id })
}

/// Forward live push-to-talk state to one session's clients. Best effort:
/// a session without a live client simply has nothing to show.
pub(in crate::server) async fn forward_voice_activity(
    id: u64,
    session_id: &str,
    activity: crate::protocol::VoiceActivity,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> ServerEvent {
    fanout_session_event(
        swarm_members,
        session_id,
        ServerEvent::VoiceActivity { activity },
    )
    .await;
    ServerEvent::Done { id }
}
