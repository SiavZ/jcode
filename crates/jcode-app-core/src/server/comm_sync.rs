// Purpose: Serve summaries, member status, context history and plan synchronization to swarm clients.
// Invariants: Check access before reading session data and release registry locks before durable I/O or client lookups.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_sync/plan.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_watchdog.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/concurrency.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// └── crates/jcode-app-core/src/server/lightweight_work.rs
use super::{ClientConnectionInfo, FileTouchService, SessionAgents, SwarmMember};
use crate::protocol::{AgentStatusSnapshot, ServerEvent, SessionActivitySnapshot};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{RwLock, mpsc};

mod plan;
pub(super) use plan::{CommResyncPlanContext, handle_comm_plan_status, handle_comm_resync_plan};

fn live_activity_snapshot(
    connections: &HashMap<String, ClientConnectionInfo>,
    session_id: &str,
    fallback_processing: bool,
) -> Option<SessionActivitySnapshot> {
    let mut processing_without_tool = false;
    let mut tool_name = None;
    for info in connections.values() {
        if info.session_id != session_id || !info.is_processing {
            continue;
        }
        if let Some(current_tool_name) = info.current_tool_name.clone() {
            tool_name = Some(current_tool_name);
            break;
        }
        processing_without_tool = true;
    }

    tool_name
        .map(|current_tool_name| SessionActivitySnapshot {
            is_processing: true,
            current_tool_name: Some(current_tool_name),
        })
        .or_else(|| {
            processing_without_tool.then_some(SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: None,
            })
        })
        .or_else(|| {
            fallback_processing.then_some(SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: None,
            })
        })
}

/// Recent-token lookback window used when reporting per-agent churn in
/// `swarm list`. Short enough to reflect "what is this agent doing right now".
pub(super) const SWARM_LIST_TOKEN_WINDOW_SECS: u64 = 10;

/// Runtime extras for a swarm member, gathered without holding the agent lock
/// for long. Used to enrich the `swarm list` roster with live activity,
/// provider/model, token churn, turn count, and todo progress.
#[derive(Default)]
pub(super) struct MemberRuntimeExtras {
    pub(super) activity: Option<SessionActivitySnapshot>,
    pub(super) provider_name: Option<String>,
    pub(super) provider_model: Option<String>,
    pub(super) provider_effort: Option<String>,
    pub(super) turn_count: Option<u64>,
    pub(super) recent_total_tokens: Option<u64>,
    pub(super) recent_output_tokens: Option<u64>,
    pub(super) recent_window_secs: Option<u64>,
    pub(super) cumulative_total_tokens: Option<u64>,
    pub(super) last_activity_age_secs: Option<u64>,
    pub(super) todos_completed: Option<usize>,
    pub(super) todos_total: Option<usize>,
}

/// Gather live runtime extras for a single member session.
///
/// `member_is_running` is used as a fallback "processing" hint when no live
/// client connection is reporting activity (e.g. headless sessions).
pub(super) async fn member_runtime_extras(
    session_id: &str,
    member_is_running: bool,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
) -> MemberRuntimeExtras {
    let activity = {
        let connections = client_connections.read().await;
        live_activity_snapshot(&connections, session_id, member_is_running)
    };

    let (provider_name, provider_model, provider_effort) = {
        let agent_sessions = sessions.read().await;
        if let Some(agent) = agent_sessions.get(session_id) {
            // Never block on a busy agent: token churn and turns come from the
            // lock-free metrics registry, so a missing provider name here just
            // means the agent is mid-turn.
            if let Ok(agent) = agent.try_lock() {
                (
                    Some(agent.provider_name()),
                    Some(agent.provider_model()),
                    agent.provider_reasoning_effort(),
                )
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        }
    };

    let metrics = crate::session_metrics::snapshot(
        session_id,
        std::time::Duration::from_secs(SWARM_LIST_TOKEN_WINDOW_SECS),
    );

    let (todos_completed, todos_total) = match crate::todo::load_todos(session_id) {
        Ok(todos) if !todos.is_empty() => {
            let completed = todos.iter().filter(|t| t.status == "completed").count();
            (Some(completed), Some(todos.len()))
        }
        _ => (None, None),
    };

    MemberRuntimeExtras {
        activity,
        provider_name,
        provider_model,
        provider_effort,
        turn_count: metrics.map(|m| m.turns),
        recent_total_tokens: metrics.and_then(|m| m.recent_total_tokens),
        recent_output_tokens: metrics.and_then(|m| m.recent_output_tokens),
        recent_window_secs: metrics.map(|_| SWARM_LIST_TOKEN_WINDOW_SECS),
        cumulative_total_tokens: metrics.and_then(|m| m.cumulative_total_tokens),
        last_activity_age_secs: metrics.and_then(|m| m.last_activity_age_secs),
        todos_completed,
        todos_total,
    }
}

async fn ensure_same_swarm_access(
    id: u64,
    req_session_id: &str,
    target_session: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> bool {
    let (req_swarm, target_swarm) = {
        let members = swarm_members.read().await;
        (
            members
                .get(req_session_id)
                .and_then(|member| member.swarm_id.clone()),
            members
                .get(target_session)
                .and_then(|member| member.swarm_id.clone()),
        )
    };

    if req_swarm.is_some() && req_swarm == target_swarm {
        true
    } else {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!(
                "Session '{}' is not in the same swarm as requester '{}'",
                target_session, req_session_id
            ),
            retry_after_secs: None,
            server_resumes: false,
        });
        false
    }
}

async fn can_read_full_context(
    req_session_id: &str,
    target_session: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> bool {
    if req_session_id == target_session {
        return true;
    }

    let members = swarm_members.read().await;
    members
        .get(req_session_id)
        .map(|member| member.role == "coordinator")
        .unwrap_or(false)
}

pub(super) async fn handle_comm_summary(
    id: u64,
    req_session_id: String,
    target_session: String,
    limit: Option<usize>,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if !ensure_same_swarm_access(
        id,
        &req_session_id,
        &target_session,
        swarm_members,
        client_event_tx,
    )
    .await
    {
        return;
    }

    let limit = limit.unwrap_or(10);
    // Clone under the registry guard, then release it before locking the agent
    // or reading persistence. A busy hosted agent must never fall back to disk.
    let agent = sessions.read().await.get(&target_session).cloned();
    if agent
        .as_ref()
        .is_some_and(|agent| agent.try_lock().is_err())
    {
        send_summary_busy(id, &target_session, client_event_tx);
        return;
    }

    let saved_id = target_session.clone();
    let durable =
        tokio::task::spawn_blocking(move || crate::session::Session::load(&saved_id)).await;
    let durable = match durable {
        Ok(Ok(session)) if session.id == target_session => Some(session),
        Ok(Ok(_)) => {
            crate::logging::warn("Summary snapshot identity does not match the requested session");
            None
        }
        Ok(Err(error)) => {
            crate::logging::debug(&format!("Cannot load summary snapshot: {error}"));
            None
        }
        Err(error) => {
            crate::logging::warn(&format!("Summary loader failed: {error}"));
            None
        }
    };

    // A previously unloaded member can revive while its durable snapshot loads.
    let agent = sessions.read().await.get(&target_session).cloned();
    let tool_calls = if let Some(agent) = agent {
        // Recheck after I/O: the agent may have started work or advanced while
        // the durable transcript was loading. Never overwrite its live state.
        let Ok(agent) = agent.try_lock() else {
            send_summary_busy(id, &target_session, client_event_tx);
            return;
        };
        let live = agent.session_for_split();
        match durable.as_ref() {
            Some(saved)
                if saved.updated_at > live.updated_at
                    // A stale resident can append newer metadata after an
                    // external read. Replay retains that read but takes the
                    // resident's timestamp, so a strict ID-prefix extension
                    // is also newer transcript evidence when timestamps tie.
                    || (saved.updated_at == live.updated_at
                        && saved.messages.len() > live.messages.len()
                        && live.messages.iter().zip(&saved.messages).all(|(live, saved)| {
                            live.id == saved.id
                        })) =>
            {
                crate::session::summarize_tool_calls(saved, limit)
            }
            _ => agent.get_tool_call_summaries(limit),
        }
    } else if let Some(saved) = durable.as_ref() {
        crate::session::summarize_tool_calls(saved, limit)
    } else {
        // Do not misrepresent unavailable/corrupt persistence as an empty
        // transcript, or expose paths, prompts, or deserialization details.
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!("Session '{}' summary is unavailable", target_session),
            retry_after_secs: None,
            server_resumes: false,
        });
        return;
    };
    let _ = client_event_tx.send(ServerEvent::CommSummaryResponse {
        id,
        session_id: target_session,
        tool_calls,
    });
}

fn send_summary_busy(
    id: u64,
    target_session: &str,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let _ = client_event_tx.send(ServerEvent::Error {
        id,
        message: format!(
            "Session '{}' is busy; try summary again shortly",
            target_session
        ),
        retry_after_secs: Some(1),
        server_resumes: false,
    });
}

#[cfg(test)]
#[path = "comm_sync_summary_tests.rs"]
mod summary_tests;

#[expect(
    clippy::too_many_arguments,
    reason = "status snapshots combine live connection state, session metadata, files touched, and optional provider/model hints"
)]
pub(super) async fn handle_comm_status(
    id: u64,
    req_session_id: String,
    target_session: String,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    file_touch: &FileTouchService,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if !ensure_same_swarm_access(
        id,
        &req_session_id,
        &target_session,
        swarm_members,
        client_event_tx,
    )
    .await
    {
        return;
    }

    // Release the member guard before taking client_connections: disconnect
    // cleanup holds client_connections.write while waiting on swarm_members.write,
    // so nesting them here wedged every resume and swarm call on the server.
    let member = swarm_members.read().await.get(&target_session).cloned();
    let snapshot = {
        let Some(member) = member else {
            let _ = client_event_tx.send(ServerEvent::Error {
                id,
                message: format!("Unknown session '{target_session}'"),
                retry_after_secs: None,
                server_resumes: false,
            });
            return;
        };

        let files_touched = file_touch
            .sorted_file_strings_for_session(&target_session)
            .await;

        let activity = {
            let connections = client_connections.read().await;
            live_activity_snapshot(&connections, &target_session, member.status == "running")
        };

        let (provider_name, provider_model) = {
            let agent_sessions = sessions.read().await;
            if let Some(agent) = agent_sessions.get(&target_session) {
                if let Ok(agent) = agent.try_lock() {
                    (Some(agent.provider_name()), Some(agent.provider_model()))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        };

        AgentStatusSnapshot {
            session_id: member.session_id.clone(),
            friendly_name: member.friendly_name.clone(),
            swarm_id: member.swarm_id.clone(),
            status: Some(member.status.clone()),
            detail: member.detail.clone(),
            role: Some(member.role.clone()),
            is_headless: Some(member.is_headless),
            live_attachments: Some(member.event_txs.len()),
            status_age_secs: Some(member.last_status_change.elapsed().as_secs()),
            last_activity_age_secs: crate::session_metrics::last_activity_age_secs(&target_session),
            stalled_secs: super::swarm_watchdog::stalled_for_secs(&target_session),
            joined_age_secs: Some(member.joined_at.elapsed().as_secs()),
            files_touched,
            activity,
            provider_name,
            provider_model,
        }
    };

    let _ = client_event_tx.send(ServerEvent::CommStatusResponse { id, snapshot });
}

pub(super) async fn handle_comm_read_context(
    id: u64,
    req_session_id: String,
    target_session: String,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if !ensure_same_swarm_access(
        id,
        &req_session_id,
        &target_session,
        swarm_members,
        client_event_tx,
    )
    .await
    {
        return;
    }

    if !can_read_full_context(&req_session_id, &target_session, swarm_members).await {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: "Only the coordinator, worktree manager, or the target session may read full context. Use summary for lightweight access.".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return;
    }

    let agent_sessions = sessions.read().await;
    if let Some(agent) = agent_sessions.get(&target_session) {
        let messages = if let Ok(agent) = agent.try_lock() {
            agent.get_history()
        } else {
            let _ = client_event_tx.send(ServerEvent::Error {
                id,
                message: format!(
                    "Session '{}' is busy; try read_context again shortly",
                    target_session
                ),
                retry_after_secs: Some(1),
                server_resumes: false,
            });
            return;
        };
        let _ = client_event_tx.send(ServerEvent::CommContextHistory {
            id,
            session_id: target_session,
            messages,
        });
    } else {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!("Unknown session '{target_session}'"),
            retry_after_secs: None,
            server_resumes: false,
        });
    }
}
