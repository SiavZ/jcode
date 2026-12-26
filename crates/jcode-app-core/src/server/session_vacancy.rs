//! Purpose: Reserve a session for restoration once the runtime its last client left is gone.
//! Invariants: Never wait for an old runtime under the reservation, because the save of its close needs that. A runtime that stays keeps its session.
use super::*;
use std::time::Duration;

/// Longer than a disconnect waits for an agent that is stuck.
const OLD_RUNTIME_PATIENCE: Duration = Duration::from_secs(5);

impl SessionManager {
    /// [`Self::reserve`] for a caller that restores the session when it is not
    /// loaded. The runtime of a client that just left lives until its
    /// connection has ended and its close is saved.
    pub(in crate::server) async fn reserve_vacant(
        &self,
        session_id: &str,
    ) -> SessionReservation<'_> {
        let deadline = tokio::time::Instant::now() + OLD_RUNTIME_PATIENCE;
        loop {
            let slot = self.reserve(session_id).await;
            if slot.existing().await.is_some()
                || slot.ensure_vacant().is_ok()
                || tokio::time::Instant::now() >= deadline
            {
                return slot;
            }
            drop(slot);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl SessionReservation<'_> {
    /// Must precede restoration, which itself may persist session state.
    pub(in crate::server) fn ensure_vacant(&self) -> Result<()> {
        let mut owners = self
            .manager
            .owners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        owners.retain(|_, owner| owner.strong_count() > 0);
        if owners
            .get(&self.session_id)
            .and_then(Weak::upgrade)
            .is_some()
        {
            bail!("Session {} still has a runtime owner", self.session_id);
        }
        Ok(())
    }
}
