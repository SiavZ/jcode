// Purpose: Register attachments, snapshot recipients and drain each turn channel through terminal logging.
// Invariants: Move the original event to the final recipient, fall back only after zero deliveries and pin publication through drain.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/server/live_status.rs
// ├── crates/jcode-app-core/src/server/state/control.rs
// ├── crates/jcode-app-core/src/server/state/interrupts.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/state_fanout_tests.rs
// ├── crates/jcode-app-core/src/server/state_turn_delivery_tests.rs
// ├── crates/jcode-app-core/src/server/turn_stop_log.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/state.rs
// ├── ./crates/jcode-app-core/src/{server.rs} ./crates/jcode-app-core/src/server/{assignment_targets.rs}
// ├── ./crates/jcode-app-core/src/server/{background_notification_tests.rs, background_progress.rs}
// ├── ./crates/jcode-app-core/src/server/{background_task_event_tests.rs, background_tasks.rs, background_wake.rs}
// ├── ./crates/jcode-app-core/src/server/{background_wake_tests.rs, bus_monitor.rs, client_actions.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_01_tests.rs, client_actions_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_03_tests.rs, client_checkpoint.rs, client_comm_channels.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_context.rs, client_comm_message.rs, client_comm_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_swarms.rs, client_comm_target_tests.rs, client_comm_targets.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_tests.rs, client_disconnect_cleanup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_event_control.rs, client_interrupt.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_cancel_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_lifecycle_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_runtime.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_socket_tests.rs, client_lifecycle_turns.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_lightweight_control.rs, client_notify.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_registry_tests.rs, client_resume_all.rs, client_runtime_types.rs}
// ├── ./crates/jcode-app-core/src/server/{client_session.rs, client_session_rename.rs, client_session_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_settings.rs, client_subscribe_context.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_turn_controls.rs, client_turn_runner.rs, comm_await.rs, comm_control.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_control_assigned.rs, comm_control_tests.rs, comm_plan.rs, comm_plan_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_report_durability_tests.rs, comm_session.rs, comm_session_agent_def_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_hook_tests.rs, comm_session_agent_policy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_stop.rs, comm_session_tests.rs, comm_spawn_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync.rs, comm_sync_summary_tests.rs, debug_command_exec.rs, debug_events.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_model_choice.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_state.rs, debug_session_admin.rs, debug_swarm_read.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_swarm_write.rs, file_activity.rs, file_activity_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{file_touch_service.rs, group_transfer.rs, group_transfer_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery.rs, idle_hibernation.rs, initialization.rs, instance.rs}
// ├── ./crates/jcode-app-core/src/server/{jade_relay.rs, lane_dispatch.rs, lightweight_member.rs, lightweight_member_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{mobile_local.rs, mobile_local_tests.rs, power_activity.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_shutdown.rs, reload_shutdown_intent_tests.rs, reload_shutdown_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_snapshots.rs, reload_tests.rs, runtime_mcp.rs, session_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{spawn_policy.rs, state_fanout_tests.rs, state_turn_delivery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{subscription_readiness.rs, swarm.rs, swarm_cascade_tests.rs, swarm_event_history.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_labels.rs, swarm_owner_tests.rs, swarm_persistence.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_persistence_hook_tests.rs, swarm_persistence_member.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_persistence_status_tests.rs, swarm_persistence_tests.rs, swarm_status.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_stop_target.rs, swarm_tests.rs, swarm_turn_cancel.rs, swarm_watchdog.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_watchdog_tests.rs, tests.rs, usage_limit_resume_restore_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_tests.rs, worker_reaper.rs, worker_revive.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{control_requests.rs, interrupt_failures.rs, system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, reload_request.rs, restore.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{swarm_attribution.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs, multiple_live_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs}
// ├── ./crates/jcode-app-core/src/server/comm_await/{status.rs, watcher.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{assign.rs, dispatch.rs, handoff.rs, plan_changes.rs, task_control.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{wake.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_double.rs, auto_worker_filter.rs, await_any.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_cache_freshness.rs, await_dependencies.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_explicit_stop.rs, await_lagged.rs, await_late_joiners.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_recovery_spam.rs, await_reload_final.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_upgrade_background.rs, progress_publication.rs}
// ├── ./crates/jcode-app-core/src/server/comm_plan/{proposal.rs}
// ├── ./crates/jcode-app-core/src/server/comm_plan_tests/{delivery.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{coordination.rs, spawn.rs, visible.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{model_updates.rs, visible.rs}
// ├── ./crates/jcode-app-core/src/server/comm_sync/{plan.rs} ./crates/jcode-app-core/src/server/debug/{connection.rs}
// ├── ./crates/jcode-app-core/src/server/debug_server_state/{commands.rs}
// ├── ./crates/jcode-app-core/src/server/debug_swarm_read/{queries.rs}
// ├── ./crates/jcode-app-core/src/server/debug_swarm_write/{messages.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer/{commands.rs, destination.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{delivery.rs, launcher.rs, listener.rs, startup.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{execution.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{service_tier.rs}
// ├── ./crates/jcode-app-core/src/server/state_fanout_tests/{benchmark.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{departure.rs, plans.rs, progress.rs, restart_notice.rs, retention.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{status_broadcast.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence/{recovery.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence_tests/{backups.rs, migration.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_tests/{fanout.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/{resync.rs} ./scripts/{probe_event_query.sh}
// └── ./scripts/{probe_swarm_event_bytes.sh}
use crate::protocol::ServerEvent;
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(test)]
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};

mod control;
mod interrupts;
mod swarm;
pub use control::SessionControlHandle;
pub(crate) use control::{background_tool_signal_for_session, register_background_tool_signal};
pub(super) use control::{
    provider_for_session, remove_background_tool_signal, rename_background_tool_signal,
};
pub(super) use interrupts::{
    SessionInterruptQueues, put_back, queue_soft_interrupt_for_session,
    queue_soft_interrupt_with_images_for_session, register_session_interrupt_queue,
    remove_session_interrupt_queue, rename_session_interrupt_queue, replace_pending_soft_interrupt,
};
pub use swarm::{
    FileAccess, SharedContext, SwarmEvent, SwarmEventType, SwarmMember, SwarmRuntime, SwarmState,
};
pub(super) use swarm::{MAX_EVENT_HISTORY, active_workers_for_root, latest_peer_touches};

pub(super) async fn register_session_event_sender(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    connection_id: &str,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) {
    let mut members = swarm_members.write().await;
    if let Some(member) = members.get_mut(session_id) {
        member.event_tx = event_tx.clone();
        member.event_txs.insert(connection_id.to_string(), event_tx);
    }
}

pub(super) async fn unregister_session_event_sender(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    connection_id: &str,
) {
    let mut members = swarm_members.write().await;
    if let Some(member) = members.get_mut(session_id) {
        member.event_txs.remove(connection_id);
        if let Some((_, tx)) = member.event_txs.iter().next() {
            member.event_tx = tx.clone();
        }
    }
}

/// Send synchronously, moving the original payload into the final live queue.
/// In particular, a closed queue must not cause a large swarm snapshot clone.
pub(super) fn send_event_to_targets<'a>(
    targets: impl IntoIterator<Item = &'a mpsc::UnboundedSender<ServerEvent>>,
    event: ServerEvent,
) -> usize {
    send_event_to_targets_recover(targets, event).unwrap_or(0)
}

/// Return the original payload when every queue is closed or rejects delivery.
/// A caller can then use its fallback without cloning successful events first.
#[allow(clippy::result_large_err)] // hands the undelivered event back so callers avoid a clone
fn send_event_to_targets_recover<'a>(
    targets: impl IntoIterator<Item = &'a mpsc::UnboundedSender<ServerEvent>>,
    event: ServerEvent,
) -> Result<usize, Box<ServerEvent>> {
    let mut targets = targets.into_iter().filter(|tx| !tx.is_closed()).peekable();
    let mut delivered = 0;
    while let Some(tx) = targets.next() {
        if targets.peek().is_none() {
            return match tx.send(event) {
                Ok(()) => Ok(delivered + 1),
                Err(error) if delivered == 0 => Err(Box::new(error.0)),
                Err(_) => Ok(delivered),
            };
        }
        delivered += usize::from(tx.send(event.clone()).is_ok());
    }
    Err(Box::new(event))
}

pub(super) fn collect_event_targets<'a>(
    members: &mut HashMap<String, SwarmMember>,
    session_ids: impl IntoIterator<Item = &'a str>,
) -> Vec<mpsc::UnboundedSender<ServerEvent>> {
    let mut targets = Vec::new();
    for sid in session_ids {
        let Some(member) = members.get_mut(sid) else {
            continue;
        };
        member.event_txs.retain(|_, tx| !tx.is_closed());
        if let Some((_, tx)) = member.event_txs.iter().next() {
            member.event_tx = tx.clone();
            targets.extend(member.event_txs.values().cloned());
        } else if !member.event_tx.is_closed() {
            targets.push(member.event_tx.clone());
        }
    }
    targets
}

// Keep sends outside the session lock without allocating for the usual single
// attachment. Multiple recipients retain their original iteration order.
enum RecipientSnapshot {
    Empty,
    One(mpsc::UnboundedSender<ServerEvent>),
    Many(Vec<mpsc::UnboundedSender<ServerEvent>>),
}

impl FromIterator<mpsc::UnboundedSender<ServerEvent>> for RecipientSnapshot {
    fn from_iter<T: IntoIterator<Item = mpsc::UnboundedSender<ServerEvent>>>(iter: T) -> Self {
        let mut iter = iter.into_iter();
        let Some(first) = iter.next() else {
            return Self::Empty;
        };
        let Some(second) = iter.next() else {
            return Self::One(first);
        };
        let mut targets = Vec::with_capacity(iter.size_hint().0.saturating_add(2).max(4));
        targets.push(first);
        targets.push(second);
        targets.extend(iter);
        Self::Many(targets)
    }
}

impl RecipientSnapshot {
    fn as_slice(&self) -> &[mpsc::UnboundedSender<ServerEvent>] {
        match self {
            Self::Empty => &[],
            Self::One(tx) => std::slice::from_ref(tx),
            Self::Many(targets) => targets,
        }
    }
}

#[cfg(test)]
#[path = "state_fanout_tests.rs"]
mod fanout_tests;

#[cfg(test)]
#[path = "state_turn_delivery_tests.rs"]
mod turn_delivery_tests;

pub(super) async fn fanout_session_event(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    event: ServerEvent,
) -> usize {
    fanout_session_event_recover(swarm_members, session_id, event)
        .await
        .unwrap_or(0)
}

#[allow(clippy::result_large_err)] // hands the undelivered event back so callers avoid a clone
async fn fanout_session_event_recover(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    event: ServerEvent,
) -> Result<usize, Box<ServerEvent>> {
    super::live_status::observe(session_id, &event);
    let targets = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(session_id) else {
            return Err(Box::new(event));
        };

        member.event_txs.retain(|_, tx| !tx.is_closed());
        crate::stream_batching::note_session_targets(session_id, member.event_txs.keys());

        if member.event_txs.is_empty() {
            RecipientSnapshot::One(member.event_tx.clone())
        } else {
            if let Some((_, tx)) = member.event_txs.iter().next() {
                member.event_tx = tx.clone();
            }
            member
                .event_txs
                .values()
                .cloned()
                .collect::<RecipientSnapshot>()
        }
    };

    send_event_to_targets_recover(targets.as_slice(), event)
}

pub(super) async fn fanout_live_client_event(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    event: ServerEvent,
) -> usize {
    let targets = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(session_id) else {
            return 0;
        };

        member.event_txs.retain(|_, tx| !tx.is_closed());
        member
            .event_txs
            .values()
            .cloned()
            .collect::<RecipientSnapshot>()
    };

    send_event_to_targets(targets.as_slice(), event)
}

/// Deliver `event` to every live attachment of `session_id` except the
/// connection that caused it.
pub(super) async fn fanout_peer_client_event(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    exclude_connection_id: &str,
    event: ServerEvent,
) -> usize {
    let targets = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(session_id) else {
            return 0;
        };
        member.event_txs.retain(|_, tx| !tx.is_closed());
        member
            .event_txs
            .iter()
            .filter(|(connection_id, _)| connection_id.as_str() != exclude_connection_id)
            .map(|(_, tx)| tx.clone())
            .collect::<RecipientSnapshot>()
    };
    send_event_to_targets(targets.as_slice(), event)
}

/// Tell the session's other attachments that `exclude_connection_id` started
/// `turn` with `content`. Always tags the turn, so an ACP client can leave its
/// approvals to the client that started it, even when there is nothing to show.
pub(super) async fn announce_peer_turn(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    session_id: &str,
    exclude_connection_id: &str,
    mut content: String,
    jarvis_voice: bool,
    turn: crate::protocol::TurnIdentity,
) {
    if content.trim().is_empty() {
        content.clear();
    } else if jarvis_voice {
        let shown = ServerEvent::SoftInterruptInjected {
            content: std::mem::take(&mut content),
            display_role: Some("jarvis_user".into()),
            point: "turn_start".into(),
            tools_skipped: None,
            client_ids: Vec::new(),
        };
        fanout_peer_client_event(swarm_members, session_id, exclude_connection_id, shown).await;
    }
    let tag = ServerEvent::PeerUserMessage {
        content,
        session_id: Some(session_id.to_string()),
        turn: Some(turn),
    };
    fanout_peer_client_event(swarm_members, session_id, exclude_connection_id, tag).await;
}

#[path = "turn_stop_log.rs"]
mod turn_stop_log;

/// Owns one turn's event queue. Closing or aborting the producer drains all
/// accepted events before releasing the runtime's publication reservation.
pub(super) struct TurnEventChannel {
    tx: mpsc::UnboundedSender<ServerEvent>,
    close: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl TurnEventChannel {
    pub(super) fn new(
        session_id: String,
        members: Arc<RwLock<HashMap<String, SwarmMember>>>,
        fallback: mpsc::UnboundedSender<ServerEvent>,
        lease: &crate::agent::TurnLease,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<ServerEvent>();
        let (close, mut closed) = tokio::sync::oneshot::channel();
        // Read the live roster only at an eligible tool boundary. A busy
        // roster defers the check rather than holding up the turn.
        lease.swarm_nudge.watch({
            let members = Arc::clone(&members);
            let session_id = session_id.clone();
            move || {
                // A busy roster is unknown, not an idle swarm. Retry at the next boundary.
                let Ok(members) = members.try_read() else {
                    return None;
                };
                active_workers_for_root(&members, &session_id)
            }
        });
        let publication = lease.publication_pin();
        let identity = lease.identity().clone();
        let task = tokio::spawn(async move {
            let _publication = publication;
            let mut stop_log = turn_stop_log::StopLog::default();
            // A hard process termination cannot emit TURN_STOP. This paired
            // marker lets investigators detect a turn with no terminal record.
            crate::logging::event_info(
                "TURN_START",
                [
                    ("session", session_id.clone()),
                    ("runtime", identity.runtime_generation.clone()),
                    ("turn", identity.turn_id.to_string()),
                ],
            );
            let started = ServerEvent::TurnStarted {
                identity: identity.clone(),
            };
            if let Err(started) = fanout_session_event_recover(&members, &session_id, started).await
            {
                let _ = fallback.send(*started);
            }
            // A usage-limit retry announces its turn again (usage_limit_resume).
            // Like the first start, that marker is not an event of the turn.
            let scoped = |event: ServerEvent| match event {
                started @ ServerEvent::TurnStarted { .. } => started,
                event => ServerEvent::TurnEvent {
                    identity: identity.clone(),
                    usage_recovery: matches!(&event, ServerEvent::Error { .. })
                        .then(crate::usage::usage_recovery_cursor),
                    event: Box::new(event),
                },
            };
            loop {
                let event = tokio::select! {
                    biased;
                    _ = &mut closed => { rx.close(); break; }
                    event = rx.recv() => event,
                };
                let Some(event) = event else {
                    break;
                };
                stop_log.observe(&session_id, &identity, &event);
                match &event {
                    ServerEvent::ToolExec { name, .. } => {
                        crate::agents_status::tool_started(&session_id, name)
                    }
                    ServerEvent::ToolDone { .. } => crate::agents_status::tool_done(&session_id),
                    _ => {}
                }
                let event = scoped(event);
                if let Err(event) = fanout_session_event_recover(&members, &session_id, event).await
                {
                    let _ = fallback.send(*event);
                }
            }
            while let Some(event) =
                (rx.recv().await).or_else(|| stop_log.finish(&session_id, &identity))
            {
                stop_log.observe(&session_id, &identity, &event);
                let event = scoped(event);
                if let Err(event) = fanout_session_event_recover(&members, &session_id, event).await
                {
                    let _ = fallback.send(*event);
                }
            }
        });
        Self {
            tx,
            close: Some(close),
            task: Some(task),
        }
    }

    pub(super) fn sender(&self) -> mpsc::UnboundedSender<ServerEvent> {
        self.tx.clone()
    }

    pub(super) async fn finish(mut self) {
        self.close.take();
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
        {
            crate::logging::warn(&format!("Turn event drain failed: {error}"));
        }
    }
}

impl Drop for TurnEventChannel {
    fn drop(&mut self) {
        // Dropping JoinHandle detaches the drain task. It must not be aborted:
        // already queued events still own the runtime publication reservation.
        self.close.take();
    }
}
