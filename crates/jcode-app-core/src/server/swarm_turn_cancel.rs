// Purpose: Cancel individual or descendant publications, active signals and pending quota retries.
// Invariants: Serialize teardown with completion and persist stopped descendants without interrupting idle workers.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/resume_and_cancel.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/publication.rs
// └── crates/jcode-app-core/src/server/swarm_publication_replacement_tests.rs
//! Explicit teardown cancels continuation ownership before dropping a runtime.
use super::*;

/// `Err`: the turn is stopped here, but the disk still holds its provider wait.
pub(in crate::server) async fn cancel_session_turn(session_id: &str) -> anyhow::Result<()> {
    cancel_session_turn_with(session_id, |_| async {}).await
}

pub(in crate::server) async fn cancel_session_turn_with<F, Fut>(
    session_id: &str,
    stopped: F,
) -> anyhow::Result<()>
where
    F: FnOnce(bool) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    if let Some(publication) = turn_publication_for(session_id).await {
        let mut state = publication.state.lock().await;
        let owns_turn = *state == TurnPublicationState::Running;
        let signals = crate::turn_cancel_registry::active_turn_signals(session_id);
        let had_turn = owns_turn
            || !signals.is_empty()
            || super::super::usage_limit_resume::has_pending_resume(session_id);
        // Before the runner hears of it: it clears a record it still owns.
        let ended = super::super::usage_limit_resume::stop_pending_resume(session_id);
        if owns_turn {
            *state = TurnPublicationState::Cancelled;
            publication.cancelled.cancel();
        }
        for signal in signals {
            signal.fire();
        }
        stopped(had_turn).await;
        ended
    } else {
        let signals = crate::turn_cancel_registry::active_turn_signals(session_id);
        let had_turn =
            !signals.is_empty() || super::super::usage_limit_resume::has_pending_resume(session_id);
        let ended = super::super::usage_limit_resume::stop_pending_resume(session_id);
        for signal in signals {
            signal.fire();
        }
        stopped(had_turn).await;
        ended
    }
}

/// Tells a person that their Stop holds only for now.
pub(in crate::server) fn stop_not_saved(session_id: &str, error: &anyhow::Error) -> ServerEvent {
    ServerEvent::Notification {
        from_session: session_id.to_string(),
        from_name: Some("Jcode".into()),
        notification_type: NotificationType::Message {
            scope: Some("runtime".into()),
            channel: None,
            tldr: None,
        },
        message: format!(
            "Jcode could not save that this turn was stopped. It could continue when the session is opened again or Jcode restarts. Stop it again when the disk works. {error:#}"
        ),
    }
}

/// Stop descendant turns and quota waits; leave idle workers alone.
pub(in crate::server) async fn cancel_spawned_descendant_turns(
    session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: Option<&Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>>,
    event_counter: Option<&Arc<std::sync::atomic::AtomicU64>>,
    swarm_event_tx: Option<&broadcast::Sender<SwarmEvent>>,
) -> Vec<String> {
    let descendants = swarm_descendants(&*swarm_members.read().await, session_id);
    let mut stopped = Vec::new();
    for descendant in descendants {
        let pending_resume = super::super::usage_limit_resume::has_pending_resume(&descendant);
        let publication = turn_publication_for(&descendant).await;
        let mut publication_state = match publication.as_ref() {
            Some(publication) => Some(publication.state.lock().await),
            None => None,
        };
        if publication_state
            .as_deref()
            .is_some_and(|state| *state != TurnPublicationState::Running)
            && !pending_resume
        {
            continue;
        }
        let signals = crate::turn_cancel_registry::active_turn_signals(&descendant);
        if signals.is_empty() && publication.is_none() && !pending_resume {
            continue;
        }
        if let Some(state) = publication_state.as_deref_mut() {
            *state = TurnPublicationState::Cancelled;
        }
        let ended = super::super::usage_limit_resume::stop_pending_resume(&descendant);
        for signal in &signals {
            signal.fire();
        }
        if let Some(publication) = &publication {
            publication.cancelled.cancel();
        }
        if let Err(error) = ended {
            let notice = stop_not_saved(&descendant, &error);
            fanout_session_event(swarm_members, session_id, notice).await;
        }
        fanout_session_event(
            swarm_members,
            &descendant,
            ServerEvent::TurnStopped {
                reason: crate::protocol::TurnStopReason::Interrupted,
                message: format!("Stopped because its coordinator {session_id} was interrupted."),
                provider_stop_reason: None,
            },
        )
        .await;
        update_member_status(
            &descendant,
            "stopped",
            Some("coordinator interrupted".to_string()),
            swarm_members,
            swarms_by_id,
            event_history,
            event_counter,
            swarm_event_tx,
        )
        .await;
        super::super::swarm_persistence::persist_member_lifecycle(&descendant, swarm_members).await;
        stopped.push(descendant);
    }
    if !stopped.is_empty() {
        let names = stopped.join(",");
        crate::logging::info(&format!(
            "SWARM_CASCADE_CANCEL coordinator={session_id} stopped={names}"
        ));
    }
    stopped
}
