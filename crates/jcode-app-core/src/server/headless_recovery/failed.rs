// Purpose: Record a headless worker whose recovery failed at startup.
// Invariants: Publish the failed status before persisting the swarm that holds it.
use super::*;

pub(super) async fn recovery_failed(server: &Server, session_id: &str, error: &anyhow::Error) {
    crate::logging::warn(&format!(
        "Failed to recover headless session {session_id}: {error}"
    ));
    update_member_status(
        session_id,
        "failed",
        Some(truncate_detail(&error.to_string(), 120)),
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        Some(&server.event_history),
        Some(&server.event_counter),
        Some(&server.swarm_event_tx),
    )
    .await;
    let swarm_id = {
        let members = server.swarm_state.members.read().await;
        members
            .get(session_id)
            .and_then(|member| member.swarm_id.clone())
    };
    if let Some(swarm_id) = swarm_id {
        persist_swarm_state_for(&swarm_id, &server.swarm_state).await;
    }
}
