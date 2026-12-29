// Purpose: Register swarm membership, identify interrupted transcripts and expose session transitions to connection handlers.
// Invariants: Exclude checkpointed user tails from pending work, persist mobile roots before handoff and prefer restored identity over provisional names.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session_rename.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/subscribe_working_dir.rs
// ├── crates/jcode-app-core/src/server/subscription_readiness.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_subscribe_context.rs
// ├── crates/jcode-app-core/src/server/client_target_attach_tests.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// └── crates/jcode-app-core/src/server/reload.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use super::swarm::notify_owner_of_unrestored_idle_workers;
use super::{
    ClientConnectionInfo, ClientDebugState, FileTouchService, SessionInterruptQueues, SwarmEvent,
    SwarmMember, SwarmState, VersionedPlan, broadcast_swarm_status, fanout_live_client_event,
    persist_swarm_state_for, register_background_tool_signal, register_session_event_sender,
    register_session_interrupt_queue, remove_background_tool_signal, remove_plan_participant,
    remove_session_channel_subscriptions, remove_session_from_swarm,
    remove_session_interrupt_queue, rename_background_tool_signal, rename_plan_participant,
    send_swarm_plan_to_session, swarm_id_for_session, unregister_session_event_sender,
    update_member_status,
};
use crate::agent::Agent;
use crate::message::ContentBlock;
use crate::protocol::{NotificationType, ServerEvent};
use crate::provider::Provider;
use crate::tool::Registry;
use crate::transport::WriteHalf;
use anyhow::Result;
use futures::FutureExt;
use jcode_agent_runtime::InterruptSignal;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

use super::SessionAgents;

#[path = "client_session_mcp.rs"]
pub(super) mod session_mcp;

type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;
const RELOAD_RESTORE_MARKER_MAX_AGE: Duration = Duration::from_secs(60);

pub(super) fn pending_at_reload(id: &str, last: Option<&crate::session::StoredMessage>) -> bool {
    let Some(m) = last else { return false };
    match m.role {
        crate::message::Role::User => {
            !m.has_context_display_role() && !super::runtime_upgrade::checkpointed_user_tail(id, m)
        }
        // A tool request at the tail never persisted its result.
        crate::message::Role::Assistant => m
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolUse { .. })),
    }
}

pub(super) fn session_was_interrupted_by_reload(agent: &Agent) -> bool {
    let messages = agent.messages();
    let Some(last) = messages.last() else {
        return false;
    };

    last.content.iter().any(|block| match block {
        ContentBlock::Text { text, .. } => {
            text.ends_with("[generation interrupted - server reloading]")
        }
        ContentBlock::ToolResult {
            content, is_error, ..
        } => {
            content == "Reload initiated. Process restarting..."
                || (is_error.unwrap_or(false)
                    && (content.contains("interrupted by server reload")
                        || content.contains("Skipped - server reloading")))
        }
        _ => false,
    })
}

pub(super) fn restored_session_was_interrupted(
    session_id: &str,
    previous_status: &crate::session::SessionStatus,
    agent: &Agent,
) -> bool {
    let last_is_reload_interrupted = session_was_interrupted_by_reload(agent);
    if agent.on_claude_code() {
        // A crash flag or a trailing user row does not authorize another
        // request. Dedicated waits, cuts and wake receipts have their own path.
        return last_is_reload_interrupted;
    }
    let pending_turn = pending_at_reload(session_id, agent.messages().last());
    let closed_pending_turn_during_reload =
        matches!(previous_status, crate::session::SessionStatus::Closed)
            && pending_turn
            && crate::server::reload_marker_active(RELOAD_RESTORE_MARKER_MAX_AGE);

    if pending_turn && matches!(previous_status, crate::session::SessionStatus::Active) {
        crate::logging::info(&format!(
            "Session {} was Active with a pending user message or tool call - treating as interrupted",
            session_id
        ));
    }

    if last_is_reload_interrupted {
        crate::logging::info(&format!(
            "Session {} contains reload interruption markers - will auto-resume",
            session_id
        ));
    }

    if closed_pending_turn_during_reload {
        crate::logging::info(&format!(
            "Session {} was Closed with a pending user message or tool call during a recent reload - treating as interrupted",
            session_id
        ));
    }

    matches!(
        previous_status,
        crate::session::SessionStatus::Crashed { .. }
    ) || (matches!(previous_status, crate::session::SessionStatus::Active) && pending_turn)
        || last_is_reload_interrupted
        || closed_pending_turn_during_reload
}

#[path = "session_reload_signals.rs"]
mod session_reload_signals;
use session_reload_signals::*;

/// An idle execution container can disappear before the first prompt. Commit
/// the root and its working directory before the phone learns its session ID.
pub(super) fn persist_new_execution_session(agent: &mut Agent) -> Result<()> {
    if crate::serverless_client::mobile_execution() {
        super::run_blocking_io(|| agent.persist_session_now())?;
    }
    Ok(())
}

mod attachment;
mod clear;
mod reload_request;
mod restore;
mod resume;
mod subscribe;

use attachment::{
    claim_live_target_agent, cleanup_detached_source_session_if_unused,
    remove_detached_source_if_unclaimed,
};
pub(super) use clear::handle_clear_session;
pub(super) use reload_request::handle_reload;
pub(super) use resume::handle_resume_session;
#[cfg(test)]
use subscribe::apply_or_defer_subscribe_working_dir;
pub(super) use subscribe::handle_subscribe;

#[allow(clippy::too_many_arguments)]
async fn ensure_client_swarm_member(
    client_session_id: &str,
    client_connection_id: &str,
    friendly_name: &Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    agent: &Arc<Mutex<Agent>>,
    swarm_enabled: bool,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
) -> bool {
    let (working_dir, derived_swarm_id, fallback_name) = {
        // A target-aware subscribe can attach to an agent that is in the middle
        // of a turn. Never wait for that turn's agent lock just to populate
        // connection metadata: doing so prevents the subscribe request from
        // completing, so subsequent state requests sit unread until the desktop
        // client times out. The persisted startup stub has the same immutable
        // identity metadata and is safe to read while the live agent is busy.
        let (working_dir, fallback_name) = match agent.try_lock() {
            Ok(agent_guard) => (
                agent_guard.working_dir().map(PathBuf::from),
                agent_guard
                    .session_short_name()
                    .map(|value| value.to_string()),
            ),
            Err(_) => {
                crate::logging::info(&format!(
                    "Subscribe metadata for busy session {} is using the persisted startup stub",
                    client_session_id
                ));
                crate::server::run_blocking_io(|| {
                    crate::session::Session::load_startup_stub(client_session_id)
                })
                .map(|session| (session.working_dir.map(PathBuf::from), session.short_name))
                .unwrap_or((None, None))
            }
        };
        let derived_swarm_id = if swarm_enabled {
            swarm_id_for_session(client_session_id)
        } else {
            None
        };
        (working_dir, derived_swarm_id, fallback_name)
    };

    // Prefer the currently restored agent/session identity over the temporary
    // name captured at raw socket accept time. During resume/reconnect bursts,
    // the temporary pre-resume session name can otherwise leak onto the real
    // resumed session and corrupt swarm metadata.
    let member_name = fallback_name.or_else(|| friendly_name.clone());
    let mut inserted = false;
    {
        let mut members = swarm_members.write().await;
        if let Some(member) = members.get_mut(client_session_id) {
            member.event_tx = client_event_tx.clone();
            member
                .event_txs
                .insert(client_connection_id.to_string(), client_event_tx.clone());
            member.swarm_enabled = swarm_enabled;
            member.is_headless = false;
            if member_name.is_some() {
                member.friendly_name = member_name.clone();
            }
        } else {
            let now = Instant::now();
            members.insert(
                client_session_id.to_string(),
                SwarmMember {
                    session_id: client_session_id.to_string(),
                    event_tx: client_event_tx.clone(),
                    event_txs: HashMap::from([(
                        client_connection_id.to_string(),
                        client_event_tx.clone(),
                    )]),
                    working_dir: working_dir.clone(),
                    swarm_id: derived_swarm_id.clone(),
                    swarm_enabled,
                    status: "ready".to_string(),
                    detail: None,
                    task_label: None,
                    friendly_name: member_name.clone(),
                    report_back_to_session_id: None,
                    latest_completion_report: None,
                    role: "agent".to_string(),
                    joined_at: now,
                    last_status_change: now,
                    is_headless: false,
                    output_tail: None,
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
            );
            inserted = true;
        }
    }

    if inserted && let Some(ref swarm_id_ref) = derived_swarm_id {
        let mut swarms = swarms_by_id.write().await;
        swarms
            .entry(swarm_id_ref.to_string())
            .or_insert_with(HashSet::new)
            .insert(client_session_id.to_string());
        drop(swarms);
        super::record_swarm_event(
            event_history,
            event_counter,
            swarm_event_tx,
            client_session_id.to_string(),
            member_name,
            Some(swarm_id_ref.to_string()),
            crate::server::SwarmEventType::MemberChange {
                action: "joined".to_string(),
            },
        )
        .await;
    }

    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "swarm_member_registered".to_string()),
            ("session_id", client_session_id.to_string()),
            ("client_connection_id", client_connection_id.to_string()),
            ("inserted", inserted.to_string()),
            ("swarm_enabled", swarm_enabled.to_string()),
            (
                "swarm_id",
                derived_swarm_id.unwrap_or_else(|| "none".to_string()),
            ),
        ],
    );

    inserted
}

pub(super) use super::subscribe_working_dir::{
    effective_subscribe_working_dir, log_ignored_subscribe_working_dir, rebind_mcp_dir,
    subscribe_working_dir_replacement,
};

#[path = "client_response_capability.rs"]
pub(super) mod response_capability;

#[path = "subscription_readiness.rs"]
mod subscription_readiness;
use subscription_readiness::{prewarm_idle_agent, subscribe_should_mark_ready};

#[path = "client_session_rename.rs"]
mod client_session_rename;
use client_session_rename::{reclaim_coordinator_slot_on_resume, rename_swarm_member_session};

pub(super) fn reload_refused(refusal: String) -> ServerEvent {
    ServerEvent::ReloadProgress {
        step: "failed".into(),
        message: format!("The server goes on without a reload: {refusal}"),
        success: Some(false),
        output: None,
    }
}

pub(super) async fn notify_live_clients(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    event: ServerEvent,
) -> usize {
    let live_sessions = {
        let members = swarm_members.read().await;
        members
            .iter()
            .filter_map(|(session_id, member)| {
                if member.event_txs.is_empty() {
                    None
                } else {
                    Some(session_id.clone())
                }
            })
            .collect::<Vec<_>>()
    };

    let mut delivered = 0;
    for session_id in &live_sessions {
        delivered += fanout_live_client_event(swarm_members, session_id, event.clone()).await;
    }
    crate::logging::info(&format!(
        "Server reload: notified {delivered} clients across {} sessions",
        live_sessions.len()
    ));
    delivered
}

pub(super) fn not_live_message(session_id: &str) -> String {
    format!("Unknown session '{session_id}': not live on this server")
}

#[cfg(test)]
#[path = "client_session_tests.rs"]
mod tests;
