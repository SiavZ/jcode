// Purpose: Check whether a session can receive a wake or resume unanswered work and reserve its idle agent.
// Invariants: Recheck membership after locking, preserve pending resume ownership and reject a blocked session lease.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// └── crates/jcode-app-core/src/server/live_turn/wake.rs
use crate::agent::Agent;
use crate::server::{SessionAgents, SwarmMember};
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{OwnedMutexGuard, RwLock};

/// A restored headless Agent is live without any client event receiver. A
/// detached TUI is not. Terminal or deliberately suspended workers must not
/// restart merely because a notification or resume-all sweep reaches them.
pub(in crate::server) fn member_accepts_automatic_turn(member: &SwarmMember) -> bool {
    member_accepts_explicit_turn(member)
        && (member.is_headless
            || !member.event_tx.is_closed()
            || member.event_txs.values().any(|tx| !tx.is_closed()))
}

/// A turn aimed at this session by name runs in a detached session too:
/// nothing else drains an idle agent's queue, so queuing it would strand it.
pub(super) fn member_accepts_explicit_turn(member: &SwarmMember) -> bool {
    !matches!(
        member.status.as_str(),
        "stopped" | "completed" | "done" | "suspended" | "paused"
    ) && !crate::server::usage_limit_resume::has_pending_resume(&member.session_id)
        && !crate::server::usage_limit_resume::replacement_pending(&member.session_id)
}

/// Queued input that gets a turn of its own when no running turn reads it.
pub(super) fn starts_turn(message: &SoftInterruptMessage) -> bool {
    crate::soft_interrupt_store::is_restored_prompt(message)
        || matches!(
            message.source,
            SoftInterruptSource::BackgroundTask | SoftInterruptSource::PeerMessage
        )
}

/// Whether an idle session still waits to run queued input, for example until
/// the disk takes its transcript again.
pub(in crate::server) fn queued_turn_waits(
    member: &SwarmMember,
    queue: &SoftInterruptQueue,
) -> bool {
    member_accepts_automatic_turn(member)
        && queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(starts_turn)
}

/// An explicit resume sweep continues unanswered work, never an empty or
/// already answered conversation. The caller still owns the Agent reservation.
pub(in crate::server) fn live_session_owes_continuation(agent: &Agent) -> bool {
    if agent.visible_conversation_message_count() == 0 {
        return false;
    }
    crate::server::reload_recovery::peek_for_session(agent.session_id())
        .unwrap_or_else(|error| {
            crate::logging::warn(&format!(
                "Could not inspect pending reload recovery: {error}"
            ));
            None
        })
        .is_some_and(|record| {
            record.status == crate::server::reload_recovery::ReloadRecoveryStatus::Pending
        })
        || crate::server::client_session::session_was_interrupted_by_reload(agent)
        || matches!(
            agent.last_visible_conversation_role(),
            Some(crate::message::Role::User)
        )
}

/// Reserve a live, eligible session's idle agent, including a restored headless
/// worker whose event receivers did not survive the restart.
///
/// The returned guard *is* the reservation: it stays held until the tracked
/// turn finishes, so two concurrent wakes cannot both observe the agent as
/// idle and then serialize behind each other (#1152).
pub(in crate::server) async fn idle_live_agent(
    session_id: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<OwnedMutexGuard<Agent>> {
    if !swarm_members
        .read()
        .await
        .get(session_id)
        .is_some_and(member_accepts_automatic_turn)
    {
        return None;
    }
    let agent =
        crate::server::worker_revive::live_or_revived_agent(session_id, sessions, swarm_members)
            .await?;

    let Ok(agent) = agent.try_lock_owned() else {
        return None;
    };
    let eligible = {
        let members = swarm_members.read().await;
        members
            .get(session_id)
            .map(member_accepts_automatic_turn)
            .unwrap_or(false)
    };
    if !eligible {
        return None;
    }

    // A session that moved to another machine (or a stale copy) cannot run
    // turns here. Starting one only produces a lease error per wake, so leave
    // the wake queued for whichever copy is runnable.
    if agent.session_lease_blocked() {
        return None;
    }
    Some(agent)
}
