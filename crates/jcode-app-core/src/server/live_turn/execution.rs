// Purpose: Launch reserved server turns, stream events and drain completions stranded behind the previous turn.
// Invariants: Claim before superseding publication, retain failed launches in the queue and release the lease before follow-up.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/release_races.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/durable_error_tests.rs
// └── crates/jcode-app-core/src/server/live_turn/wake.rs
use super::eligibility::member_accepts_explicit_turn;
use super::*;
use tokio::sync::{OwnedMutexGuard, mpsc};

use crate::server::reload_recovery::recovery_turns;
use crate::server::turn_failover::process_reserved_locked_context_with_server_failover;
use crate::server::usage_limit_resume::ResumeOutcome;

/// Spawn `message` as a full tracked turn in a live session.
///
/// Mirrors the client-initiated turn lifecycle: the swarm member is marked
/// `running` before the turn starts and `ready` (with a completion report) or
/// `failed` when it finishes. A synthetic terminal `Done { id: 0 }` (or
/// `Error { id: 0, .. }`) is fanned out to attached clients so their UI can
/// finish rendering the externally started turn.
pub(in crate::server) async fn spawn_tracked_live_turn(
    session_id: &str,
    agent: OwnedMutexGuard<Agent>,
    message: String,
    system_reminder: Option<String>,
    display_role: Option<crate::session::StoredDisplayRole>,
    status_detail: Option<String>,
    swarm: LiveTurnSwarmContext,
) -> bool {
    spawn_tracked_live_turn_with_images(
        session_id,
        agent,
        LiveTurnInput {
            message,
            images: Vec::new(),
            inline_html: false,
            system_reminder,
            // Only server wakes default to a system notice. Mobile sends
            // bypass this wrapper and already fan out a PeerUserMessage.
            display_role: Some(display_role.unwrap_or(crate::session::StoredDisplayRole::System)),
            status_detail,
            delivery: None,
        },
        swarm,
    )
    .await
    .is_some()
}

/// Returns the started turn's identity, or `None` when no turn started.
pub(in crate::server) async fn spawn_tracked_live_turn_with_images(
    session_id: &str,
    agent: OwnedMutexGuard<Agent>,
    input: LiveTurnInput,
    swarm: LiveTurnSwarmContext,
) -> Option<crate::protocol::TurnIdentity> {
    // Claim before superseding the session's publication: while another turn
    // still owns the lease the claim fails, and that turn must keep its
    // terminal Done/Error.
    let reserved = reserve_live_turn(session_id, &agent)?;
    let identity = reserved.1.identity().clone();
    // Only a prompt a person sent from another device has no display role. One
    // a restore kept was sent before the approval was lost.
    let restored = input.delivery.as_deref();
    let restored = restored.is_some_and(crate::soft_interrupt_store::is_restored_id);
    if input.display_role.is_none() && !restored {
        crate::tool::client_approval::turn_starts(session_id);
    }
    // Direct callers can explicitly replace a waiting turn. Automatic wake
    // callers have already refused sessions whose provider wait still owns it.
    crate::server::usage_limit_resume::cancel_pending_resume(session_id);
    let publication = crate::server::swarm::begin_turn_publication(session_id).await;
    spawn_reserved_live_turn(session_id, agent, input, swarm, publication, reserved)
        .await
        .then_some(identity)
}

pub(in crate::server) async fn spawn_tracked_live_turn_with_publication(
    session_id: &str,
    agent: OwnedMutexGuard<Agent>,
    input: LiveTurnInput,
    swarm: LiveTurnSwarmContext,
    publication: Arc<crate::server::swarm::TurnPublication>,
) -> bool {
    let Some(reserved) = reserve_live_turn(session_id, &agent) else {
        return false;
    };
    spawn_reserved_live_turn(session_id, agent, input, swarm, publication, reserved).await
}

async fn spawn_reserved_live_turn(
    session_id: &str,
    mut agent: OwnedMutexGuard<Agent>,
    input: LiveTurnInput,
    swarm: LiveTurnSwarmContext,
    publication: Arc<crate::server::swarm::TurnPublication>,
    (_admission, turn_lease): (
        crate::runtime_activity::ActivityReservation,
        crate::agent::TurnLease,
    ),
) -> bool {
    let LiveTurnInput {
        message,
        images,
        inline_html,
        system_reminder,
        display_role,
        status_detail,
        mut delivery,
    } = input;
    // No client sends this input again, so a failed save must not lose it.
    if !message.trim().is_empty() || !images.is_empty() {
        delivery.get_or_insert_with(crate::soft_interrupt_store::new_delivery_id);
    }
    if swarm
        .members
        .read()
        .await
        .get(session_id)
        .is_some_and(|member| member.report_back_to_session_id.is_some())
    {
        agent.set_inline_output_tap(true);
    }
    let mut accepted = false;
    publication
        .publish_start(async {
            if !swarm
                .members
                .read()
                .await
                .get(session_id)
                .is_some_and(|member| {
                    member_accepts_automatic_turn(member)
                        || (swarm.explicit_target && member_accepts_explicit_turn(member))
                        || swarm.recovery_reload_id.is_some()
                            && crate::server::reload_recovery::has_pending_for_session(session_id)
                })
            {
                return;
            }
            update_member_status(
                session_id,
                "running",
                status_detail,
                &swarm.members,
                &swarm.swarms_by_id,
                Some(&swarm.event_history),
                Some(&swarm.event_counter),
                Some(&swarm.event_tx),
            )
            .await;
            crate::server::swarm_persistence::persist_member_lifecycle(session_id, &swarm.members)
                .await;
            accepted = true;
        })
        .await;
    if !accepted {
        return false;
    }
    recovery_turns::accepted(
        session_id,
        turn_lease.identity(),
        true,
        system_reminder.as_deref(),
        "server_turn_accepted",
    );

    let (fallback, _) = mpsc::unbounded_channel();
    let events = crate::server::state::TurnEventChannel::new(
        session_id.to_string(),
        Arc::clone(&swarm.members),
        fallback,
        &turn_lease,
    );
    let event_tx = events.sender();
    let session_id = session_id.to_string();
    let agent_arc = OwnedMutexGuard::mutex(&agent).clone();
    let follow_up_agent = Arc::clone(&agent_arc);
    // No client request started this turn, so run it as the session's lane.
    let owner = session_id.clone();
    let turn = crate::session_env::with_session_client_terminal_env(&owner, async move {
        let start_message_index = agent.message_count();
        let resume_reminder = system_reminder.clone();
        let pending_queue = agent.soft_interrupt_queue();
        let signal = agent.graceful_shutdown_signal();
        let kept = unsaved::input_to_keep(delivery.clone(), &message, &images, display_role);
        agent.turn_delivery = delivery;
        let (result, stop_reason) = catch_live_turn_panic(async {
            publication
                .run(signal, async {
                    let Some(display_role) = display_role else {
                        return crate::tool::inline_html::ISSUER
                            .scope(
                                inline_html.then(|| session_id.clone()),
                                crate::server::turn_failover::process_reserved_locked_message_with_server_failover(
                                    &mut agent,
                                    &turn_lease,
                                    &message,
                                    images,
                                    system_reminder,
                                    event_tx.clone(),
                                ),
                            )
                            .await;
                    };
                    process_reserved_locked_context_with_server_failover(
                        &mut agent,
                        &turn_lease,
                        &message,
                        system_reminder,
                        display_role,
                        event_tx.clone(),
                    )
                    .await
                })
                .await
                .unwrap_or(Ok(()))
        })
        .await;
        if let (Some(kept), Err(error)) = (kept, &result) {
            keep_unsaved(&mut agent, kept, error);
        }
        // Any other turn that failed before it saved its input leaves the copy
        // on disk.
        agent.turn_delivery = None;
        let completion_report = result
            .is_ok()
            .then(|| agent.latest_assistant_text_after(start_message_index))
            .flatten();
        // A usage limit that resets later is a pause, not a failure: wait for
        // the reset and continue the same turn (bounded, see
        // usage_limit_resume). Other errors and panics fail as before.
        let (result, completion_report, mut reservation) = match result {
            Err(error) if stop_reason == crate::protocol::TurnStopReason::Failure => {
                match crate::server::usage_limit_resume::resume_turn_after_usage_limit_with_publication(
                    agent_arc,
                    Some(agent),
                    &session_id,
                    error,
                    resume_reminder,
                    &event_tx,
                    &swarm,
                    &|plan| swarm.on_wait(plan),
                    Some(&publication),
                    Some(&turn_lease),
                )
                .await
                {
                    ResumeOutcome::NotUsageLimit { error, guard } => {
                        (Err((error, None)), None, guard)
                    }
                    ResumeOutcome::Failed {
                        error,
                        retry_after_secs,
                        guard,
                    } => (Err((error, retry_after_secs)), None, guard),
                    ResumeOutcome::Completed {
                        guard,
                        completion_report,
                    } => (Ok(()), completion_report, Some(guard)),
                    ResumeOutcome::Superseded => return,
                }
            }
            Err(error) => {
                let retry_after_secs = crate::server::usage_limit_resume::error_retry_after_secs(&error);
                (Err((error, retry_after_secs)), None, Some(agent))
            }
            Ok(()) => (Ok(()), completion_report, Some(agent)),
        };
        // A deliberate empty reply (a stale provider wake, also one dropped
        // at a usage-limit resume) did no work.
        let quiet = result.is_ok()
            && reservation
                .as_ref()
                .is_some_and(|agent| agent.last_turn_no_reply());
        // Keep the reservation until after the terminal status is published.
        // Releasing it earlier lets a follow-up wake reserve the agent and
        // publish `running`, which this turn's later `ready`/`failed` would
        // then overwrite, hiding the newer turn and suppressing its
        // coordinator completion notification.
        let pending = pending_queue.lock().map(|queue| queue.len()).unwrap_or(0);
        if pending > 0
            && event_tx
                .send(ServerEvent::SoftInterruptQueue { pending })
                .is_err()
        {
            crate::logging::debug("Live turn queue receiver closed before pending count delivery");
        }
        if let (Err((error, _)), Some(agent)) = (&result, reservation.as_mut()) {
            let message = crate::util::format_error_chain(error);
            publication
                .publish_start(async {
                    if let Err(persist_error) = agent.persist_turn_error(&message) {
                        crate::logging::warn(&format!(
                            "Could not persist failed turn for {session_id}: {persist_error:#}"
                        ));
                    }
                })
                .await;
        }
        recovery_turns::ended(&session_id, turn_lease.identity(), result.is_ok());
        finish_live_turn(
            &session_id,
            &publication,
            result,
            completion_report,
            quiet,
            stop_reason,
            &event_tx,
            &swarm,
        )
        .await;
        drop(reservation);
        events.finish().await;
        drop(turn_lease);
        let follow_up = LiveTurnSwarmContext::new(
            &swarm.members,
            &swarm.swarms_by_id,
            &swarm.event_history,
            &swarm.event_counter,
            &swarm.event_tx,
        );
        run_stranded_background_completions(session_id, follow_up_agent, follow_up).await;
    });
    crate::runtime_activity::spawn_session(&owner, turn);
    true
}

/// A background completion or peer message arriving after the last interrupt
/// drain, while the turn still holds the agent, is queued, and nothing drains
/// it until the user prompts. Once the turn has released the agent, start the
/// follow-up turn for that completion or peer message.
///
/// Boxed with an explicit `Send` bound: it runs from the spawned turn it can
/// start, so the compiler cannot infer `Send` through that cycle.
pub(in crate::server) fn run_stranded_background_completions(
    session_id: String,
    agent: Arc<tokio::sync::Mutex<Agent>>,
    swarm: LiveTurnSwarmContext,
) -> futures::future::BoxFuture<'static, ()> {
    Box::pin(async move {
        tell_unread_wakes(&session_id, &swarm.members).await;
        let Ok(held) = Arc::clone(&agent).try_lock_owned() else {
            // Its holder may be no turn, such as an attach that reads the model
            // list. Then nothing else would drain the queue.
            let now = std::future::ready(());
            spawn_stranded_background_completions_after_release(now, session_id, agent, swarm);
            return;
        };
        run_stranded_locked(session_id, held, swarm).await;
    })
}

/// Returns true when a queued message could not start a turn and was kept.
pub(super) fn run_stranded_locked(
    session_id: String,
    mut agent: tokio::sync::OwnedMutexGuard<Agent>,
    swarm: LiveTurnSwarmContext,
) -> futures::future::BoxFuture<'static, bool> {
    use jcode_agent_runtime::SoftInterruptSource;
    Box::pin(async move {
        let queue = agent.soft_interrupt_queue();
        // A wake whose output a turn already showed has nothing to run.
        if let Ok(mut pending) = queue.lock() {
            let spent = pending.extract_if(.., |message| agent.is_spent_wake(message));
            agent.forget_soft_interrupts(spent.filter_map(|message| message.client_id).collect());
        }
        // A session refusing automatic turns (e.g. a pending usage-limit
        // resume), or one that moved elsewhere or is a stale copy, keeps them
        // queued for whichever copy can run them.
        if agent.session_lease_blocked()
            || !swarm
                .members
                .read()
                .await
                .get(&session_id)
                .is_some_and(member_accepts_automatic_turn)
        {
            return false;
        }
        let starts_turn = |message: &SoftInterruptMessage| {
            crate::soft_interrupt_store::is_restored_prompt(message)
                || matches!(
                    message.source,
                    SoftInterruptSource::BackgroundTask | SoftInterruptSource::PeerMessage
                )
        };
        let waits = queue
            .lock()
            .is_ok_and(|queue| queue.iter().any(starts_turn));
        // On a disk that takes no save the turn would only fail again.
        if waits && let Some(delay) = agent.disk_retry_delay() {
            unsaved::retry_later(session_id, &mut agent, swarm, delay);
            return false;
        }
        let stranded = {
            let Ok(mut pending) = queue.lock() else {
                return false;
            };
            let Some(index) = pending.iter().position(starts_turn) else {
                return false;
            };
            // The new turn drains the rest at its next safe point, keeping
            // each peer's envelope and display entry separate.
            pending.remove(index)
        };
        let started = if crate::soft_interrupt_store::is_restored_prompt(&stranded) {
            let input = LiveTurnInput::queued(&stranded, false);
            start_prompt(&session_id, agent, input, &swarm).await
        } else {
            let detail =
                Some(truncate_detail(&stranded.content, 120)).filter(|detail| !detail.is_empty());
            let input = LiveTurnInput {
                system_reminder: Some(
                    "Queued context arrived as the previous turn finished. Review the message and continue if useful."
                        .to_string(),
                ),
                display_role: Some(crate::session::StoredDisplayRole::System),
                status_detail: detail,
                ..LiveTurnInput::queued(&stranded, false)
            };
            spawn_tracked_live_turn_with_images(&session_id, agent, input, swarm)
                .await
                .is_some()
        };
        if !started {
            // Not runnable now: keep them queued, ahead of anything newer.
            crate::server::state::put_back(&queue, stranded);
        }
        !started
    })
}

/// [`run_stranded_background_completions`] for a client turn. Its completion
/// reconciler keeps the turn's publication pin, and so the turn gate, until
/// it has joined the turn task, so a follow-up started from inside that task
/// cannot claim the agent and would stay queued. Start it from its own task
/// once the turn is `released`.
pub(in crate::server) fn spawn_stranded_background_completions_after_release(
    released: impl std::future::Future<Output = ()> + Send + 'static,
    session_id: String,
    agent: Arc<tokio::sync::Mutex<Agent>>,
    swarm: LiveTurnSwarmContext,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        released.await;
        loop {
            // Waits for the mutex: its holder may be no turn at all (a client
            // queuing a wake), so nothing else would drain what it queued.
            let guard = Arc::clone(&agent).lock_owned().await;
            let release = guard.server_turn_observer().active_released();
            if !run_stranded_locked(session_id.clone(), guard, swarm.clone()).await {
                return;
            }
            // A finishing turn still holds its lease and may have run its
            // final drain already; look again once it lets go.
            let Some(release) = release else {
                return;
            };
            release.await;
        }
    })
}
