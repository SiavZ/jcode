// Purpose: Admit user prompts, reserved retries and provider wakes to the current session.
// Invariants: Serialize claims with the agent lock and strip a delivered reminder without losing accompanying user input.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/server/client_account_retry.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/server/client_turn_controls.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/request_watchdog.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_03_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/control_requests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/interrupt_failures.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// └── crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
use super::*;

#[path = "client_completion.rs"]
mod completion;
pub(in crate::server) use completion::complete_client_turn;
pub(super) use completion::{reconcile_processing_completions, record_processing_completion};

#[path = "client_interrupt.rs"]
mod interrupt;
pub(super) use interrupt::cancel_processing_message;

#[path = "client_turn_controls.rs"]
mod controls;
pub(super) use controls::{
    append_context_message, cancel_soft_interrupts_by_id, clear_soft_interrupts,
    move_tool_to_background, queue_soft_interrupt, queue_wake_for_parked_turn,
    send_pending_account_notices, try_available_models_snapshot,
};

#[path = "client_turn_runner.rs"]
mod runner;
const PROMPT_AGENT_LOCK_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(200)
} else {
    std::time::Duration::from_secs(10)
};

/// A send whose reload continuation reminder was already delivered is a pure
/// replay only when it carries no user content. A queued follow-up combined
/// with that reminder must still run (only the reminder is dropped).
fn delivered_replay_is_reminder_only(content: &str, image_count: usize) -> bool {
    content.trim().is_empty() && image_count == 0
}

pub(super) use runner::AcceptedTurn;
#[allow(clippy::too_many_arguments)]
pub(super) async fn start_processing_message(
    sessions: &SessionAgents,
    retry: Option<&mut account_retry::AccountRetry>,
    message: ProcessingMessage,
    client_session_id: &str,
    state: &mut ProcessingState<'_>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    processing_done_tx: &mpsc::UnboundedSender<ProcessingCompletion>,
    client_terminal_env: Vec<(String, String)>,
    swarm: &SwarmStatusRefs<'_>,
) -> Option<AcceptedTurn> {
    start_processing_turn(
        sessions,
        retry,
        message,
        client_session_id,
        state,
        agent,
        client_event_tx,
        processing_done_tx,
        client_terminal_env,
        swarm,
        None,
        None,
    )
    .await
}

/// Start a runner that delivers the session's queued messages once it can.
pub(super) fn spawn_queue_drain(
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    swarm: &SwarmStatusRefs<'_>,
) {
    crate::server::live_turn::spawn_stranded_background_completions_after_release(
        std::future::ready(()),
        session_id.to_string(),
        Arc::clone(agent),
        crate::server::live_turn::LiveTurnSwarmContext::new(
            swarm.members,
            swarm.swarms_by_id,
            swarm.event_history,
            swarm.event_counter,
            swarm.event_tx,
        ),
    );
}

/// `claimed`: a turn lease the caller took over from a cancelled retry;
/// `replacement`: the guard from cancelling it, held until the claim.
#[allow(clippy::too_many_arguments)]
pub(super) async fn start_processing_message_with_lease(
    sessions: &SessionAgents,
    retry: Option<&mut account_retry::AccountRetry>,
    message: ProcessingMessage,
    client_session_id: &str,
    state: &mut ProcessingState<'_>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    processing_done_tx: &mpsc::UnboundedSender<ProcessingCompletion>,
    client_terminal_env: Vec<(String, String)>,
    swarm: &SwarmStatusRefs<'_>,
    claimed: Option<crate::agent::TurnLease>,
    origin: Option<(&str, Option<ServerEvent>)>,
    replacement: Option<super::super::usage_limit_resume::Replacement>,
) -> Option<AcceptedTurn> {
    let accepted = start_processing_turn(
        sessions,
        retry,
        message,
        client_session_id,
        state,
        agent,
        client_event_tx,
        processing_done_tx,
        client_terminal_env,
        swarm,
        claimed,
        origin,
    )
    .await;
    let replaced = replacement.is_some();
    // Before any drain: a drain refuses to run while a replacement is pending.
    drop(replacement);
    // Rejected (e.g. an unknown skill): the cancelled retry ran no final
    // drain, so what it queued, such as a wake, still needs one.
    if replaced && !*state.client_is_processing {
        spawn_queue_drain(client_session_id, agent, swarm);
    }
    accepted
}

/// The reminder's continuation, when it must not run (again).
pub(super) fn replay_of(session_id: &str, reminder: &str) -> Option<recovery_turns::Replay> {
    recovery_turns::replay(session_id, reminder).unwrap_or_else(|error| {
        crate::logging::warn(&format!(
            "Failed to inspect reload recovery replay session={session_id}: {error}"
        ));
        None
    })
}

/// Whether a prompt whose sender did not say so was typed by a person. The
/// terminal's loop and overnight prompts read like one, but it sends them itself.
fn looks_typed(prompt: &str, images: bool) -> bool {
    crate::session::is_authentic_user_input(prompt, images)
        && !prompt.starts_with("[Timed loop: ")
        && !prompt.starts_with("Overnight auto-poke for run `")
}

/// Returns the accepted turn, or `None` when the message was refused.
#[allow(clippy::too_many_arguments)]
async fn start_processing_turn(
    sessions: &SessionAgents,
    retry: Option<&mut account_retry::AccountRetry>,
    mut message: ProcessingMessage,
    client_session_id: &str,
    state: &mut ProcessingState<'_>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    processing_done_tx: &mpsc::UnboundedSender<ProcessingCompletion>,
    client_terminal_env: Vec<(String, String)>,
    swarm: &SwarmStatusRefs<'_>,
    claimed: Option<crate::agent::TurnLease>,
    origin: Option<(&str, Option<ServerEvent>)>,
) -> Option<AcceptedTurn> {
    let id = message.id;
    if server_reload_starting() {
        crate::logging::info(&format!(
            "Rejecting new message for session {} because server reload is starting",
            client_session_id
        ));
        let _ = client_event_tx.send(ServerEvent::Reloading { new_socket: None });
        return None;
    }

    if *state.client_is_processing {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: "Already processing a message".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return None;
    }

    // Serialize recovery acceptance with the agent lock across connections.
    // A stale History frame may submit the same reminder after its first turn.
    let wake = message.images.is_empty() && jcode_message_types::is_provider_wake(&message.content);
    // A prompt waits only briefly: this runs on the connection's request loop,
    // and a turn holding the agent may be waiting for this same connection to
    // answer a tool approval or cancel, which it can only read once we return.
    let mut agent_guard = if wake {
        agent.lock().await
    } else {
        match tokio::time::timeout(PROMPT_AGENT_LOCK_WAIT, agent.lock()).await {
            Ok(guard) => guard,
            Err(_) => {
                send_agent_busy_error(id, "message", client_session_id, false, client_event_tx);
                return None;
            }
        }
    };
    if agent_guard.on_claude_code()
        && let Some((_, Some(event @ ServerEvent::SoftInterruptInjected { client_ids, .. }))) =
            &origin
        && let Some(client) = client_ids.first()
    {
        let reserved = crate::soft_interrupt_store::steer::reserved(client_session_id);
        if agent_guard.has_steer_receipt(client)
            || reserved.as_ref().is_ok_and(|ids| ids.contains(client))
        {
            if client_event_tx.send(event.clone()).is_ok() {
                drop(client_event_tx.send(ServerEvent::Done { id }));
            }
            return None;
        }
        if let Err(error) = reserved {
            drop(client_event_tx.send(ServerEvent::Error {
                id,
                message: error.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            }));
            return None;
        }
    }
    let mut turn_lease = match claimed.map_or_else(|| agent_guard.claim_server_turn(), Ok) {
        // Checked after the claim: a prompt replacing a cancelled retry may
        // have just freed the gate for itself and not yet taken it.
        Ok(lease)
            if !(wake
                && super::super::usage_limit_resume::replacement_pending(client_session_id)) =>
        {
            lease
        }
        Err(error) if !wake => {
            let _ = client_event_tx.send(ServerEvent::Error {
                server_resumes: false,
                id,
                message: error.to_string(),
                retry_after_secs: None,
            });
            return None;
        }
        // A wake forwarded as another turn ends, or while a prompt replaces a
        // retry, joins the queue; the runner started at release delivers it.
        claim => {
            drop(claim);
            agent_guard.queue_soft_interrupt(
                message.content,
                Vec::new(),
                false,
                SoftInterruptSource::BackgroundTask,
            );
            // The holder may be no turn (a mutation such as `/clear`) that
            // would drain it at release.
            spawn_queue_drain(client_session_id, agent, swarm);
            let _ = client_event_tx.send(ServerEvent::Done { id });
            return None;
        }
    };
    if let Some((owner, pickup)) = origin {
        turn_lease.input_owner = owner.to_owned();
        turn_lease.pickup = pickup.map(|event| (client_event_tx.clone(), Box::new(event)));
    }
    // The dispatcher's check ran unlocked; a provider switch since then must
    // not turn a forwarded wake into a prompt for another model.
    if wake
        && agent_guard
            .provider_handle()
            .is_stale_wake(&message.content)
    {
        let _ = client_event_tx.send(ServerEvent::Done { id });
        return None;
    }
    let attempt = match retry {
        Some(retry) => match retry.begin(&agent_guard, &message) {
            Ok(attempt) => attempt,
            Err(error) => {
                if let Err(error) = client_event_tx.send(ServerEvent::Error {
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                }) {
                    crate::logging::debug(&format!(
                        "Client disconnected before account retry error delivery: {error}"
                    ));
                }
                return None;
            }
        },
        None => None,
    };
    if let Some(reminder) = message.system_reminder.as_deref()
        && let Some(replay) = replay_of(client_session_id, reminder)
    {
        if replay.rest.is_none()
            && delivered_replay_is_reminder_only(&message.content, message.images.len())
        {
            crate::logging::info(&format!(
                "Suppressing delivered reload recovery replay session={} id={}",
                client_session_id, id
            ));
            let _ = client_event_tx.send(shutdown::replay_end(replay.superseded, id));
            return None;
        }
        // After a reload the client combines a queued user follow-up, or other
        // hidden text, with the reload continuation into one send. Only the
        // continuation is a replay. Suppressing the whole message silently
        // dropped the user's queued prompt, so take it out and run the rest.
        crate::logging::info(&format!(
            "Stripping delivered reload recovery reminder but keeping queued content session={} id={} content_chars={} images={}",
            client_session_id,
            id,
            message.content.chars().count(),
            message.images.len()
        ));
        message.system_reminder = replay.rest;
    }
    if !agent_guard.set_remote_active_skill(message.active_skill.clone()) {
        let skill_name = message.active_skill.as_deref().unwrap_or("");
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!("Skill '{skill_name}' is not installed on the server"),
            retry_after_secs: None,
            server_resumes: false,
        });
        return None;
    }

    // A wake is the provider's own follow-up: the client still owes the cut turn.
    recovery_turns::accepted(
        client_session_id,
        turn_lease.identity(),
        wake,
        message.system_reminder.as_deref(),
        "client_message_accepted",
    );
    // Only now: a refused prompt starts no turn, so it must not lift the
    // refusal a lost tool approval left.
    if !wake
        && message
            .typed
            .unwrap_or_else(|| looks_typed(&message.content, !message.images.is_empty()))
    {
        crate::tool::client_approval::turn_starts(client_session_id);
    }
    // A rejected request or a suppressed replay does not supersede the error.
    if agent_guard.session_id() == client_session_id {
        sessions.forget_turn_failure(client_session_id, None);
    }
    let sessions = Arc::downgrade(sessions);
    let status_title = agent_guard.session_display_title_or_name();
    drop(agent_guard);

    *state.client_is_processing = true;
    crate::agents_status::turn_started(client_session_id, &status_title);
    *state.message_id = Some(id);
    *state.session_id = Some(client_session_id.to_string());

    runner::launch(
        sessions,
        attempt,
        message,
        client_session_id,
        state,
        agent,
        client_event_tx,
        processing_done_tx,
        client_terminal_env,
        swarm,
        turn_lease,
    )
    .await
}
#[cfg(test)]
mod delivered_replay_tests {
    use super::delivered_replay_is_reminder_only;

    #[test]
    fn reminder_only_replay_is_suppressed() {
        assert!(delivered_replay_is_reminder_only("", 0));
        assert!(delivered_replay_is_reminder_only("  \n", 0));
    }

    #[test]
    fn queued_followup_with_delivered_reminder_is_not_suppressed() {
        assert!(!delivered_replay_is_reminder_only(
            "please also fix the tests",
            0
        ));
        assert!(!delivered_replay_is_reminder_only("", 1));
    }
}
