// Purpose: Start turns for prompts a person sent from the phone or the relay, also when they waited in a queue.
// Invariants: A waiting prompt leaves the queue only under the guard that starts its turn, and only in the runtime that owns the session.
use super::*;
use crate::server::SessionAgents;
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
use tokio::sync::OwnedMutexGuard;

/// Lock `agent` once no turn owns it.
pub(in crate::server) async fn lock_between_turns(
    agent: &Arc<tokio::sync::Mutex<Agent>>,
) -> OwnedMutexGuard<Agent> {
    loop {
        let guard = Arc::clone(agent).lock_owned().await;
        let Some(released) = guard.server_turn_observer().active_released() else {
            return guard;
        };
        drop(guard);
        released.await;
    }
}

/// A user's prompt joined the running turn's queue. Once that turn ended, take
/// the prompt back if nothing read it, so that it can start its own turn. Its
/// copy on disk stays until that turn has saved it.
pub(in crate::server) async fn take_back_unread_prompt(
    session_id: &str,
    sessions: &SessionAgents,
    agent: &Arc<tokio::sync::Mutex<Agent>>,
    content: &str,
) -> Option<(OwnedMutexGuard<Agent>, SoftInterruptMessage)> {
    let guard = lock_between_turns(agent).await;
    // A turn that waits for its usage limit reads the queue when it goes on.
    if crate::server::usage_limit_resume::has_pending_resume(session_id)
        || guard.session_lease_blocked()
    {
        return None;
    }
    // Unloaded while it waited: the next attach runs the copy on disk.
    let runtime = guard.server_turn_observer();
    if !sessions
        .turn_observer(session_id)
        .is_some_and(|live| live.runtime_generation() == runtime.runtime_generation())
    {
        return None;
    }
    let queue = guard.soft_interrupt_queue();
    let message = {
        let mut queue = queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = queue.iter().position(|message| {
            message.source == SoftInterruptSource::User && message.content == content
        })?;
        queue.remove(index)
    };
    Some((guard, message))
}

/// A person's prompt that a dead process or an unloaded session left behind.
pub(super) fn is_restored_prompt(message: &SoftInterruptMessage) -> bool {
    message.client_id.as_deref() == Some(crate::soft_interrupt_store::RESTORED_PROMPT)
}

/// Run a person's prompt as a turn of its own. False when no turn started.
pub(in crate::server) async fn start_prompt(
    session_id: &str,
    agent: OwnedMutexGuard<Agent>,
    input: LiveTurnInput,
    swarm: &LiveTurnSwarmContext,
) -> bool {
    let content = input.message.clone();
    let Some(turn) =
        spawn_tracked_live_turn_with_images(session_id, agent, input, swarm.clone()).await
    else {
        return false;
    };
    // Windows attached to the session only receive the turn's stream, so show
    // them the prompt that started it.
    crate::server::fanout_live_client_event(
        &swarm.members,
        session_id,
        ServerEvent::PeerUserMessage {
            content,
            session_id: Some(session_id.to_string()),
            turn: Some(turn),
        },
    )
    .await;
    true
}
