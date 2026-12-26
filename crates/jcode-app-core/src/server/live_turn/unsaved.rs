// Purpose: Queue the input of a turn again when no file holds it, and run it once the disk takes saves.
// Invariants: Only input that no model read goes back. One task per runtime waits for the disk, and it holds no agent while it waits.
use super::execution::run_stranded_locked;
use super::*;
use jcode_agent_runtime::SoftInterruptSource;
use tokio::sync::OwnedMutexGuard;

/// The queue entry for a turn's input, should the turn not be able to save it.
pub(super) fn input_to_keep(
    delivery: Option<String>,
    message: &str,
    images: &[(String, String)],
    display_role: Option<crate::session::StoredDisplayRole>,
) -> Option<SoftInterruptMessage> {
    let mut kept = SoftInterruptMessage {
        content: message.to_string(),
        images: images.to_vec(),
        urgent: false,
        source: match display_role {
            None => SoftInterruptSource::User,
            // Only this source is checked for a wake whose output was shown.
            Some(_) if jcode_message_types::is_provider_wake(message) => {
                SoftInterruptSource::BackgroundTask
            }
            Some(_) => SoftInterruptSource::PeerMessage,
        },
        client_id: Some(delivery?),
    };
    // A drain runs it: no task waits for this prompt any more.
    crate::soft_interrupt_store::mark_prompt(&mut kept);
    Some(kept)
}

/// After a turn that ended with `error`: queue its input again, first in line,
/// if the transcript does not hold it because it could not be saved.
pub(in crate::server) fn keep_unsaved(
    agent: &mut Agent,
    mut input: SoftInterruptMessage,
    error: &anyhow::Error,
) {
    let unsaved = agent.turn_delivery.is_some()
        && (crate::session::SessionSaveError::is(error) || agent.session_lease_blocked());
    if !unsaved {
        return;
    }
    let queue = agent.soft_interrupt_queue();
    let mut pending = queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A message that never waited has no copy yet.
    crate::soft_interrupt_store::add(agent.session_id(), &mut input);
    pending.insert(0, input);
}

/// Drain the queue again after `delay`.
pub(super) fn retry_later(
    session_id: String,
    agent: &mut OwnedMutexGuard<Agent>,
    swarm: LiveTurnSwarmContext,
    delay: std::time::Duration,
) {
    if !agent.schedule_disk_retry() {
        return;
    }
    let runtime = Arc::downgrade(OwnedMutexGuard::mutex(agent));
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        // Unloaded meanwhile: the next attach reads the copy on disk.
        let Some(agent) = runtime.upgrade() else {
            return;
        };
        let mut agent = lock_between_turns(&agent).await;
        agent.disk_retry_due();
        run_stranded_locked(session_id, agent, swarm).await;
    });
}
