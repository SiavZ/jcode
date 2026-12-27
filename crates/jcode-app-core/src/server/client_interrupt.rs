// Purpose: Cancel an attached turn, update swarm status and emit scoped interruption events.
// Invariants: Capture the turn identity before release and keep terminal events tied to the cancelled request.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_interrupt.rs
// └── crates/jcode-app-core/src/server/client_processing.rs
use super::*;

pub(in crate::server::client_lifecycle) async fn cancel_processing_message(
    state: &mut ProcessingState<'_>,
    session_control: &SessionControlHandle,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &SwarmStatusRefs<'_>,
    request_id: Option<u64>,
    request_decoded_at: Option<Instant>,
    sessions: Option<&SessionAgents>,
) {
    // Capture before cancellation releases the reservation. Modern clients
    // reject unscoped terminal events to protect newer turns from stale ones.
    let identity = sessions
        .and_then(|sessions| sessions.turn_observer(&session_control.session_id))
        .and_then(|observer| {
            let (latest, active) = observer.snapshot();
            active.or_else(|| {
                (latest > 0).then(|| crate::protocol::TurnIdentity {
                    runtime_generation: observer.runtime_generation().to_owned(),
                    turn_id: latest,
                })
            })
        });
    let scoped = |event| match &identity {
        Some(identity) => ServerEvent::TurnEvent {
            identity: identity.clone(),
            usage_recovery: matches!(&event, ServerEvent::Error { .. })
                .then(crate::usage::usage_recovery_cursor),
            event: Box::new(event),
        },
        None => event,
    };
    let cancel_start = Instant::now();
    let session_label = state
        .session_id
        .as_deref()
        .unwrap_or(session_control.session_id.as_str())
        .to_string();
    // Stop can race reporting after the stream's guard has gone. Only discard
    // this turn's record, never a successor's failure.
    let forget_cancelled_failure = || {
        if let (Some(sessions), Some(owner)) = (sessions, identity.as_ref()) {
            sessions.forget_turn_failure(&session_label, Some(owner));
        }
    };
    // A server-owned turn waiting for its quota reset has no active turn or
    // local task. Cancel its resume before the idle path acknowledges the stop.
    let stopped_session = session_label.as_str();
    let ended =
        crate::server::swarm::cancel_session_turn_with(stopped_session, |had_turn| async move {
            if had_turn {
                update_member_status(
                    stopped_session,
                    "stopped",
                    Some("cancelled".into()),
                    swarm.members,
                    swarm.swarms_by_id,
                    Some(swarm.event_history),
                    Some(swarm.event_counter),
                    Some(swarm.event_tx),
                )
                .await;
                crate::server::swarm_persistence::persist_member_lifecycle(
                    stopped_session,
                    swarm.members,
                )
                .await;
            }
        })
        .await;
    if let Err(error) = ended {
        let notice = crate::server::swarm::stop_not_saved(stopped_session, &error);
        if crate::server::state::fanout_session_event(
            swarm.members,
            stopped_session,
            notice.clone(),
        )
        .await
            == 0
            && client_event_tx.send(notice).is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
    }
    // Stopping a session also stops the workers it spawned. This runs on
    // every path, including the idle one: a coordinator waiting on
    // `await_members` has no running turn of its own while its workers do.
    crate::server::swarm::cancel_spawned_descendant_turns(
        &session_control.session_id,
        swarm.members,
        swarm.swarms_by_id,
        Some(swarm.event_history),
        Some(swarm.event_counter),
        Some(swarm.event_tx),
    )
    .await;
    crate::logging::info(&format!(
        "SERVER_INTERRUPT_CANCEL_RECEIVED request_id={:?} session={} control_session={} client_processing={} message_id={:?} has_task={} decoded_age_ms={:?}",
        request_id,
        session_label,
        session_control.session_id,
        *state.client_is_processing,
        *state.message_id,
        state.task.is_some(),
        request_decoded_at.map(|instant| instant.elapsed().as_millis())
    ));
    if let Some(mut handle) = state.task.take() {
        if handle.is_finished() {
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_IGNORED_FINISHED request_id={:?} session={} message_id={:?} total_ms={}",
                request_id,
                session_label,
                *state.message_id,
                cancel_start.elapsed().as_millis()
            ));
            *state.task = Some(handle);
            return;
        }
        let stopped = ServerEvent::TurnStopped {
            reason: crate::protocol::TurnStopReason::Interrupted,
            message: "The turn was interrupted by a cancellation request.".into(),
            provider_stop_reason: None,
        };
        // Publish before signalling: the worker can finish cooperatively and
        // emit Done immediately after request_cancel.
        if crate::server::state::fanout_session_event(
            swarm.members,
            &session_label,
            stopped.clone(),
        )
        .await
            == 0
            && client_event_tx.send(stopped).is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        let cancel_epoch = session_control.request_cancel();
        crate::logging::info(&format!(
            "SERVER_INTERRUPT_CANCEL_SIGNALLED request_id={:?} session={} message_id={:?} wait_ms=500",
            request_id, session_label, *state.message_id
        ));
        match tokio::time::timeout(std::time::Duration::from_millis(500), &mut handle).await {
            Ok(_) => {
                crate::logging::info(&format!(
                    "SERVER_INTERRUPT_CANCEL_COOPERATIVE_DONE request_id={:?} session={} message_id={:?} elapsed_ms={}",
                    request_id,
                    session_label,
                    *state.message_id,
                    cancel_start.elapsed().as_millis()
                ));
            }
            Err(_) => {
                crate::logging::warn(&format!(
                    "SERVER_INTERRUPT_CANCEL_COOPERATIVE_TIMEOUT request_id={:?} session={} message_id={:?} elapsed_ms={} action=abort_task",
                    request_id,
                    session_label,
                    *state.message_id,
                    cancel_start.elapsed().as_millis()
                ));
                handle.abort();
                match tokio::time::timeout(std::time::Duration::from_millis(2000), handle).await {
                    Ok(_) => crate::logging::info(&format!(
                        "SERVER_INTERRUPT_CANCEL_ABORT_RELEASED request_id={:?} session={} elapsed_ms={}",
                        request_id,
                        session_label,
                        cancel_start.elapsed().as_millis()
                    )),
                    Err(_) => crate::logging::warn(&format!(
                        "SERVER_INTERRUPT_CANCEL_ABORT_RELEASE_TIMEOUT request_id={:?} session={} elapsed_ms={} wait_ms=2000",
                        request_id,
                        session_label,
                        cancel_start.elapsed().as_millis()
                    )),
                }
            }
        }
        forget_cancelled_failure();
        // Only clear the cancel we fired: a newer cancel (repeated Esc, jade
        // relay, another connection) must not be erased before its target
        // observes it (issue #428).
        session_control.reset_cancel_if_epoch(cancel_epoch);
        *state.task = None;
        *state.client_is_processing = false;
        if let Some(session_id) = state.session_id.take() {
            update_member_status(
                &session_id,
                "stopped",
                Some("cancelled".to_string()),
                swarm.members,
                swarm.swarms_by_id,
                Some(swarm.event_history),
                Some(swarm.event_counter),
                Some(swarm.event_tx),
            )
            .await;
        }
        if let Some(message_id) = state.message_id.take() {
            if client_event_tx
                .send(scoped(ServerEvent::Interrupted))
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            if client_event_tx
                .send(scoped(ServerEvent::Done { id: message_id }))
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_EVENTS_EMITTED request_id={:?} session={} interrupted=true done_id={} total_ms={}",
                request_id,
                session_label,
                message_id,
                cancel_start.elapsed().as_millis()
            ));
        }
    } else {
        crate::logging::warn(&format!(
            "SERVER_INTERRUPT_CANCEL_NO_LOCAL_TASK request_id={:?} session={} control_session={} client_processing={} message_id={:?}; signalling session cancel handle anyway",
            request_id,
            session_label,
            session_control.session_id,
            *state.client_is_processing,
            *state.message_id
        ));
        // Nothing is running anywhere for this session, so there is no turn to
        // interrupt and arming the signal can only harm the *next* one: the
        // deferred reset below runs 500ms later, and a message sent inside
        // that window starts with the cancel flag already set and dies
        // immediately, with no reply and no error. Report the interrupt and
        // stop. Sessions whose turn is owned by another connection still take
        // the signalling path, since the registry sees those turns.
        if !crate::turn_cancel_registry::has_active_turn(&session_control.session_id) {
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_IDLE_NOOP request_id={:?} session={}",
                request_id, session_label
            ));
            *state.client_is_processing = false;
            if client_event_tx
                .send(scoped(ServerEvent::Interrupted))
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            if let Some(message_id) = state.message_id.take()
                && client_event_tx
                    .send(scoped(ServerEvent::Done { id: message_id }))
                    .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
        let stopped = ServerEvent::TurnStopped {
            reason: crate::protocol::TurnStopReason::Interrupted,
            message: "The turn was interrupted by a cancellation request.".into(),
            provider_stop_reason: None,
        };
        // Publish before signalling: the worker can finish cooperatively and
        // emit Done immediately after request_cancel.
        if crate::server::state::fanout_session_event(
            swarm.members,
            &session_label,
            stopped.clone(),
        )
        .await
            == 0
            && client_event_tx.send(stopped).is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        let cancel_epoch = session_control.request_cancel();
        forget_cancelled_failure();
        let reset_control = session_control.clone();
        tokio::spawn(async move {
            // The running turn is not owned by this connection (post-reload
            // recovery, server-initiated turn, or attach), so we cannot await
            // it. Clear the flag later so the *next* turn is not aborted by a
            // stale cancel, but only if no newer cancel fired in the meantime:
            // an unconditional reset here used to erase rapid repeated Esc
            // cancels before the busy turn observed them (issue #428).
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            reset_control.reset_cancel_if_epoch(cancel_epoch);
        });
        *state.client_is_processing = false;
        let status_session_id = state
            .session_id
            .take()
            .unwrap_or_else(|| session_control.session_id.clone());
        update_member_status(
            &status_session_id,
            "stopped",
            Some("cancelled".to_string()),
            swarm.members,
            swarm.swarms_by_id,
            Some(swarm.event_history),
            Some(swarm.event_counter),
            Some(swarm.event_tx),
        )
        .await;
        if client_event_tx
            .send(scoped(ServerEvent::Interrupted))
            .is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        if let Some(message_id) = state.message_id.take() {
            if client_event_tx
                .send(scoped(ServerEvent::Done { id: message_id }))
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_EVENTS_EMITTED request_id={:?} session={} interrupted=true done_id={} total_ms={}",
                request_id,
                session_label,
                message_id,
                cancel_start.elapsed().as_millis()
            ));
        } else {
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_EVENTS_EMITTED request_id={:?} session={} interrupted=true done_id=None total_ms={}",
                request_id,
                session_label,
                cancel_start.elapsed().as_millis()
            ));
        }
    }
}
