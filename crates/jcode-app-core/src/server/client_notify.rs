// Purpose: Deliver scheduled notifications and applet actions to their owning sessions.
// Invariants: Persist applet changes before delivery and queue a busy recipient only when immediate execution cannot take the turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/tool/applet.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-base/src/applets.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_03_tests.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// └── crates/jcode-app-core/src/server/lightweight_messaging.rs
use super::*;

pub(in crate::server) struct NotifySessionContext<'a> {
    pub sessions: &'a SessionAgents,
    pub soft_interrupt_queues: &'a SessionInterruptQueues,
    pub client_connections: &'a Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    pub swarm_members: &'a Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub swarms_by_id: &'a Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub event_history: &'a Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    pub event_counter: &'a Arc<std::sync::atomic::AtomicU64>,
    pub swarm_event_tx: &'a broadcast::Sender<SwarmEvent>,
    pub client_event_tx: &'a mpsc::UnboundedSender<ServerEvent>,
}

pub(in crate::server) async fn handle_notify_session(
    id: u64,
    session_id: String,
    message: String,
    ctx: NotifySessionContext<'_>,
) {
    notify_session(id, session_id, message, ctx, false).await;
}

/// `park_when_unowned` queues the message for the session's next resume when
/// no turn can start (applet actions); the scheduler instead hears not-live.
async fn notify_session(
    id: u64,
    session_id: String,
    message: String,
    ctx: NotifySessionContext<'_>,
    park_when_unowned: bool,
) {
    let target_has_client = {
        let connections = ctx.client_connections.read().await;
        connections
            .values()
            .any(|connection| connection.session_id == session_id)
    };

    let swarm = || {
        crate::server::live_turn::LiveTurnSwarmContext::new(
            ctx.swarm_members,
            ctx.swarms_by_id,
            ctx.event_history,
            ctx.event_counter,
            ctx.swarm_event_tx,
        )
    };
    let ran_immediately = crate::server::live_turn::run_live_system_turn_if_idle(
        &session_id,
        &message,
        ctx.sessions,
        swarm(),
    )
    .await
        || (!target_has_client
            && crate::server::live_turn::run_detached_system_turn_if_idle(
                &session_id,
                &message,
                ctx.sessions,
                swarm(),
            )
            .await);

    // With no client and no headless worker, nothing here drains a queued
    // message. Report not-live so the scheduler runs it on the server's agent,
    // unless a usage-limit wait owns the continuation and will drain it.
    if !ran_immediately
        && !park_when_unowned
        && !target_has_client
        && !crate::server::usage_limit_resume::has_pending_resume(&session_id)
        && !ctx
            .swarm_members
            .read()
            .await
            .get(&session_id)
            .is_some_and(|member| member.is_headless)
    {
        if ctx
            .client_event_tx
            .send(ServerEvent::Error {
                id,
                message: format!("Session '{}' is not currently live", session_id),
                retry_after_secs: None,
                server_resumes: false,
            })
            .is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        return;
    }

    let queued_interrupt = if ran_immediately {
        false
    } else {
        crate::server::background_tasks::queue_wake(
            &session_id,
            message.clone(),
            SoftInterruptSource::PeerMessage,
            ctx.sessions,
            ctx.soft_interrupt_queues,
            swarm(),
        )
        .await
    };

    // A queued wake shows itself in the chat when it is read, like one that ran
    // at once. Only a wake nobody can read is shown here.
    let notified = if ran_immediately || queued_interrupt {
        false
    } else {
        let members = ctx.swarm_members.read().await;
        if members.contains_key(&session_id) {
            drop(members);
            fanout_session_event(
                ctx.swarm_members,
                &session_id,
                ServerEvent::Notification {
                    from_session: "schedule".to_string(),
                    from_name: Some("scheduled task".to_string()),
                    notification_type: NotificationType::Message {
                        scope: Some("scheduled".to_string()),
                        channel: None,
                        tldr: None,
                    },
                    message: message.clone(),
                },
            )
            .await
                > 0
        } else {
            false
        }
    };

    if ran_immediately || notified || queued_interrupt {
        if ctx.client_event_tx.send(ServerEvent::Done { id }).is_err() {
            crate::logging::debug("Client disconnected before event delivery");
        }
    } else {
        if ctx
            .client_event_tx
            .send(ServerEvent::Error {
                id,
                message: format!("Session '{}' is not currently live", session_id),
                retry_after_secs: None,
                server_resumes: false,
            })
            .is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
    }
}

/// A user pressed something in an agent applet: store its state, publish, then
/// resolve a waiting `applet` tool call or wake the agent like a notification.
pub(in crate::server) async fn handle_applet_action(
    id: u64,
    session_id: String,
    instance: String,
    action: jcode_applet_types::Action,
    state: serde_json::Value,
    source_key: Option<String>,
    ctx: NotifySessionContext<'_>,
) {
    let stored = match crate::applets::set_state(&session_id, &instance, state) {
        Ok(stored) => stored,
        Err(error) => {
            if ctx
                .client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };
    let (snapshot, inst) = stored;
    crate::tool::applet::publish(&session_id, snapshot);
    let message = crate::tool::applet::format_action_message(
        &instance,
        &inst.document.title,
        &action,
        &inst.document.state,
        source_key.as_deref(),
    );
    if crate::tool::applet::deliver_to_waiter(&session_id, &instance, message.clone()) {
        if ctx.client_event_tx.send(ServerEvent::Done { id }).is_err() {
            crate::logging::debug("Client disconnected before event delivery");
        }
        return;
    }
    notify_session(id, session_id, message, ctx, true).await;
}

/// The user closed an agent applet. No agent wake.
pub(in crate::server) fn handle_close_applet(
    id: u64,
    session_id: String,
    instance: String,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    match crate::applets::close(&session_id, &instance) {
        Ok((snapshot, _)) => {
            crate::tool::applet::publish(&session_id, snapshot);
            if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                crate::logging::debug("Client disconnected before event delivery");
            }
        }
        Err(error) => {
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
        }
    }
}
