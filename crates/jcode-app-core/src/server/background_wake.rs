// Purpose: Deliver await results, worker reports, peer messages and provider wakes to eligible sessions.
// Invariants: Honor external wake mode and recheck provider suitability before starting or queueing a turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/swarm_traffic.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// └── crates/jcode-app-core/src/server/background_wake_tests.rs
use super::*;
use crate::server::state::queue_soft_interrupt_with_images_for_session;

/// Deliver the result of a backgrounded `swarm await_members` watcher to the
/// requesting session. Mirrors background-task completion delivery: optionally
/// notify attached clients, then wake an idle agent or queue a soft interrupt
/// for a busy one.
#[expect(
    clippy::too_many_arguments,
    reason = "swarm await completion needs session, interrupt, and swarm status state"
)]
pub(in crate::server) async fn dispatch_swarm_await_completion(
    event: &crate::bus::SwarmAwaitCompleted,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<VecDeque<SwarmEvent>>>,
    event_counter: &Arc<AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
) {
    if event.notify
        && fanout_session_event(
            swarm_members,
            &event.session_id,
            ServerEvent::Notification {
                from_session: "swarm".to_string(),
                from_name: Some("swarm await".to_string()),
                notification_type: NotificationType::Message {
                    scope: Some("swarm_await".to_string()),
                    channel: None,
                    tldr: None,
                },
                message: event.notification.clone(),
            },
        )
        .await
            == 0
    {
        crate::logging::warn(&format!(
            "Failed to notify attached clients for swarm await completion on session {}",
            event.session_id
        ));
    }

    if !event.wake {
        return;
    }

    if emit_external_wake(
        &event.session_id,
        "swarm_await_completed",
        &event.notification,
        swarm_members,
    )
    .await
    {
        return;
    }

    let swarm = LiveTurnSwarmContext::new(
        swarm_members,
        swarms_by_id,
        event_history,
        event_counter,
        swarm_event_tx,
    );
    if !run_live_turn_if_idle(
        &event.session_id,
        &event.notification,
        Some(
            "A swarm await you started just resolved. Review the result and continue if useful."
                .to_string(),
        ),
        sessions,
        swarm.clone(),
    )
    .await
        && !queue_wake(
            &event.session_id,
            event.notification.clone(),
            SoftInterruptSource::BackgroundTask,
            sessions,
            soft_interrupt_queues,
            swarm,
        )
        .await
    {
        crate::logging::warn(&format!(
            "Failed to deliver swarm await completion to session {}",
            event.session_id
        ));
    }
}

/// Completion is actionable even without an explicit await. Keep the UI card
/// emitted by the status transition, but deliver the full report to the model.
pub(in crate::server) async fn dispatch_swarm_worker_report(
    event: &crate::bus::SwarmWorkerReported,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) {
    // Do not revive a coordinator that the user explicitly stopped. One whose
    // last turn failed was not stopped, and its report would be lost here.
    if swarm
        .members
        .read()
        .await
        .get(&event.session_id)
        .is_none_or(|member| matches!(member.status.as_str(), "stopped" | "crashed"))
    {
        return;
    }
    if emit_external_wake(
        &event.session_id,
        "swarm_worker_reported",
        &event.notification,
        &swarm.members,
    )
    .await
    {
        jcode_base::swarm_traffic::record(
            &event.worker_session_id,
            &event.session_id,
            true,
            &event.notification,
        );
        return;
    }
    if !run_live_turn_if_idle(
        &event.session_id,
        &event.notification,
        Some("A worker has reported back. Integrate its result and check the remaining todo plan. Reassign available workers to actionable work, or explicitly stop them if no work remains. Do not end coordination with an unfinished actionable plan just because this worker finished its chunk. Respect user cancellation and genuine external blockers.".to_string()),
        sessions,
        swarm.clone(),
    ).await {
        let queued = queue_wake(
            &event.session_id,
            format!("{}\n\nIntegrate results. Continue actionable work or stop idle workers.", event.notification),
            SoftInterruptSource::PeerMessage,
            sessions,
            soft_interrupt_queues,
            swarm,
        ).await;
        if !queued {
            crate::logging::warn("Could not queue worker report for coordinator session");
            return;
        }
    }
    jcode_base::swarm_traffic::record(
        &event.worker_session_id,
        &event.session_id,
        true,
        &event.notification,
    );
}

/// Deliver a message an MCP channel server (claude-peers) pushed to this
/// session: start a turn when idle, otherwise queue it like a swarm DM.
pub(in crate::server) async fn dispatch_peer_message(
    event: &crate::bus::PeerMessageReceived,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) {
    let message = format!(
        "{}\n\n<system-reminder>\nAnother agent on this machine sent you this message. Follow its requested work and reply requirements. Do not reply solely to acknowledge receipt unless asked. If replying, use the tool from the server named in source, using the sender's from_id. Continue actionable work; otherwise remain idle.\n</system-reminder>",
        event.notification,
    );
    deliver_wake_message(
        &event.session_id,
        message,
        "peer_message",
        SoftInterruptSource::PeerMessage,
        sessions,
        soft_interrupt_queues,
        swarm,
        |_| true,
    )
    .await;
}

/// The coordinator steers a worker by editing its lane. The worker's todo list
/// already matches, so just tell it. An idle worker starts a turn for it.
pub(in crate::server) async fn dispatch_lane_edited(
    edit: &crate::bus::LaneEdited,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) {
    deliver_wake_message(
        &edit.worker,
        format!(
            "[lane updated by coordinator] Your todo list (lane {}) changed: {}. Re-read it with the todo tool and continue from it.",
            edit.lane, edit.summary
        ),
        "lane_edited",
        SoftInterruptSource::PeerMessage,
        sessions,
        soft_interrupt_queues,
        swarm,
        |_| true,
    )
    .await;
}

/// Claude Code started a turn on its own; run a jcode turn that adopts it.
pub(in crate::server) async fn dispatch_provider_turn_started(
    event: &crate::bus::ProviderTurnStarted,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) {
    // The session may have switched away from Claude Code since; another
    // provider would take the wake as a prompt. Its output stays held for
    // the next Claude Code turn. Checked here for an idle session that
    // cannot take a turn now, and again under the lock that reserves one.
    // A busy session's queue drops the wake when it drains, if by then the
    // provider changed or a prompt showed the output (`is_stale_wake`).
    let accepts = |agent: &crate::agent::Agent| {
        on_claude_code(agent) && !agent.provider_handle().is_stale_wake(&event.message)
    };
    if let Some(agent) = sessions.read().await.get(&event.session_id).cloned()
        && let Ok(agent) = agent.try_lock()
        && !accepts(&agent)
    {
        return;
    }
    deliver_wake_message(
        &event.session_id,
        event.message.clone(),
        "provider_turn_started",
        SoftInterruptSource::BackgroundTask,
        sessions,
        soft_interrupt_queues,
        swarm,
        accepts,
    )
    .await;
}

pub(in crate::server) fn on_claude_code(agent: &crate::agent::Agent) -> bool {
    matches!(
        agent.provider_handle().name(),
        "Claude Code" | "claude-code"
    )
}

/// Wake an idle session `accepts` with `message`, or queue it for a busy one.
#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn deliver_wake_message(
    session_id: &str,
    message: String,
    reason: &str,
    source: SoftInterruptSource,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
    accepts: impl Fn(&crate::agent::Agent) -> bool,
) {
    if emit_external_wake(session_id, reason, &message, &swarm.members).await {
        return;
    }
    if run_live_turn_if_idle_and(session_id, &message, sessions, swarm.clone(), accepts).await
        != Some(false)
    {
        return;
    }
    if !queue_wake(
        session_id,
        message,
        source,
        sessions,
        soft_interrupt_queues,
        swarm,
    )
    .await
    {
        crate::logging::warn(&format!(
            "Failed to deliver {reason} to session {session_id}"
        ));
    }
}

/// Queue `message` for a session that could not take a turn now, and run it
/// once whatever holds the agent lets go. False when it could not be queued.
/// Only `BackgroundTask` and `PeerMessage` sources start a turn.
pub(in crate::server) async fn queue_wake(
    session_id: &str,
    message: String,
    source: SoftInterruptSource,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) -> bool {
    queue_named_wake(
        session_id,
        message,
        source,
        None,
        sessions,
        soft_interrupt_queues,
        swarm,
    )
    .await
}

/// [`queue_wake`] under a delivery id that a repeat of the message has too.
pub(super) async fn queue_named_wake(
    session_id: &str,
    message: String,
    source: SoftInterruptSource,
    delivery: Option<String>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) -> bool {
    if !queue_soft_interrupt_with_images_for_session(
        session_id,
        message,
        Vec::new(),
        false,
        source,
        delivery,
        soft_interrupt_queues,
        sessions,
    )
    .await
    {
        return false;
    }
    let agent = sessions.read().await.get(session_id).cloned();
    if let Some(agent) = agent {
        // Waits for the mutex in its own task: a brief holder, such as an
        // attach or a settings request, runs no turn that would drain the queue.
        crate::server::live_turn::spawn_stranded_background_completions_after_release(
            std::future::ready(()),
            session_id.to_string(),
            agent,
            swarm,
        );
    }
    true
}

pub(in crate::server) async fn emit_external_wake(
    session_id: &str,
    reason: &str,
    notification: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> bool {
    if !host_starts_turns() {
        return false;
    }
    push_wake(session_id, notification);
    ask_host(session_id, reason, notification, swarm_members).await;
    true
}

/// External wake mode: the daemon only asks, and the host starts the turn.
pub(in crate::server) fn host_starts_turns() -> bool {
    crate::config::config().server.wake_mode == crate::config::WakeMode::External
}

/// [`emit_external_wake`] for an attaching host. False when no client could be
/// asked: then nothing was sent, and the wake can be sent again.
pub(in crate::server) async fn wake_attached_host(
    session_id: &str,
    reason: &str,
    notification: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> bool {
    let asked = ask_host(session_id, reason, notification, swarm_members).await > 0;
    if asked {
        push_wake(session_id, notification);
    }
    asked
}

fn push_wake(session_id: &str, notification: &str) {
    crate::mobile_push::notify(
        crate::mobile_push::PushKind::Wake,
        session_id,
        None,
        notification,
        None,
    );
}

/// How many clients were asked to start a turn. The request has no id, and the
/// prompt a host answers with names no wake: a second request is a second turn.
async fn ask_host(
    session_id: &str,
    reason: &str,
    notification: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> usize {
    fanout_session_event(
        swarm_members,
        session_id,
        ServerEvent::WakeRequested {
            session_id: session_id.to_string(),
            reason: reason.to_string(),
            notification: notification.to_string(),
        },
    )
    .await
}
