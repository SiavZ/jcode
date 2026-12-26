// Purpose: End what a closed session still has waiting, so that nothing of it runs at a later attach.
// Invariants: Call it once the running turn is cancelled, because a turn that ends can put its input back in the queue.
use super::reload_recovery::recovery_turns;
use super::state::SessionInterruptQueues;

/// The session was closed and no client shows it: its owed continuation, its
/// queued input and the wakes a reload kept for it are over.
pub async fn end_closed_session(session_id: &str) {
    recovery_turns::session_closed(session_id);
    if let Err(error) = crate::soft_interrupt_store::clear(session_id) {
        crate::logging::warn(&format!(
            "Could not drop the queued input of closed session {session_id}: {error:#}"
        ));
    }
    crate::background::global()
        .end_reload_wakes(session_id, |_| true)
        .await;
}

/// [`end_closed_session`] in the daemon, which may still have it loaded.
pub(super) async fn end_loaded(session_id: &str, queues: &SessionInterruptQueues) {
    let queue = queues.read().await.get(session_id).cloned();
    if let Some(queue) = queue {
        queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    end_closed_session(session_id).await;
}
