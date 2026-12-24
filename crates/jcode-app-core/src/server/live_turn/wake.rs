// Purpose: Start conditional, system or explicitly detached turns against eligible sessions.
// Invariants: Check the caller predicate under the agent lock and preserve pending wait ownership even for explicit targets.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-base/src/session.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/resume_and_cancel.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// └── crates/jcode-app-core/src/server/live_turn.rs
use super::eligibility::member_accepts_explicit_turn;
use super::*;
use crate::server::SessionAgents;

/// Run `message` immediately as a tracked turn if the session is live and
/// idle. Returns `true` when the turn was started.
pub(in crate::server) async fn run_live_turn_if_idle(
    session_id: &str,
    message: &str,
    system_reminder: Option<String>,
    sessions: &SessionAgents,
    swarm: LiveTurnSwarmContext,
) -> bool {
    let Some(agent) = idle_live_agent(session_id, sessions, &swarm.members).await else {
        return false;
    };
    let detail = Some(truncate_detail(message, 120)).filter(|detail| !detail.is_empty());
    spawn_tracked_live_turn(
        session_id,
        agent,
        message.to_string(),
        system_reminder,
        None,
        detail,
        swarm,
    )
    .await
}

/// Like [`run_live_turn_if_idle`], for an agent `accepts` approves, checked
/// under the lock that reserves the turn. `None` when it refused the agent.
pub(in crate::server) async fn run_live_turn_if_idle_and(
    session_id: &str,
    message: &str,
    sessions: &SessionAgents,
    swarm: LiveTurnSwarmContext,
    accepts: impl Fn(&Agent) -> bool,
) -> Option<bool> {
    let Some(agent) = idle_live_agent(session_id, sessions, &swarm.members).await else {
        return Some(false);
    };
    if !accepts(&agent) {
        return None;
    }
    let detail = Some(truncate_detail(message, 120)).filter(|detail| !detail.is_empty());
    Some(
        spawn_tracked_live_turn(
            session_id,
            agent,
            message.to_string(),
            None,
            None,
            detail,
            swarm,
        )
        .await,
    )
}

pub(in crate::server) async fn run_live_system_turn_if_idle(
    session_id: &str,
    message: &str,
    sessions: &SessionAgents,
    swarm: LiveTurnSwarmContext,
) -> bool {
    let Some(agent) = idle_live_agent(session_id, sessions, &swarm.members).await else {
        return false;
    };
    let detail = Some(truncate_detail(message, 120)).filter(|detail| !detail.is_empty());
    spawn_tracked_live_turn(
        session_id,
        agent,
        message.to_string(),
        None,
        Some(crate::session::StoredDisplayRole::System),
        detail,
        swarm,
    )
    .await
}

/// [`run_live_system_turn_if_idle`] for a session loaded here with no client
/// attached, such as a detached SSH TUI that asked to continue on disconnect.
pub(in crate::server) async fn run_detached_system_turn_if_idle(
    session_id: &str,
    message: &str,
    sessions: &SessionAgents,
    mut swarm: LiveTurnSwarmContext,
) -> bool {
    // Check before the spawn helper, which cancels a pending usage-limit resume.
    if !swarm
        .members
        .read()
        .await
        .get(session_id)
        .is_some_and(member_accepts_explicit_turn)
    {
        return false;
    }
    let Some(agent) = sessions.read().await.get(session_id).cloned() else {
        return false;
    };
    let Ok(agent) = agent.try_lock_owned() else {
        return false;
    };
    if agent.session_lease_blocked() {
        return false;
    }
    swarm.explicit_target = true;
    let detail = Some(truncate_detail(message, 120)).filter(|detail| !detail.is_empty());
    spawn_tracked_live_turn(
        session_id,
        agent,
        message.to_string(),
        None,
        Some(crate::session::StoredDisplayRole::System),
        detail,
        swarm,
    )
    .await
}

/// Tell the attached clients of a Claude Code wake that a restart cut off. The
/// Claude Code process that held its output is gone, so no turn can run it.
pub(super) async fn tell_unread_wakes(
    session_id: &str,
    members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    if !matches!(
        crate::soft_interrupt_store::unread_wakes(session_id, false),
        Ok(1..)
    ) {
        return;
    }
    let told = crate::server::fanout_live_client_event(
        members,
        session_id,
        ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("background_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: UNREAD_WAKE.to_string(),
        },
    )
    .await;
    if told > 0
        && let Err(error) = crate::soft_interrupt_store::unread_wakes(session_id, true)
    {
        crate::logging::warn(&format!(
            "Could not drop the unread wake of {session_id}: {error:#}"
        ));
    }
}

pub(super) const UNREAD_WAKE: &str = "Claude Code background work reported back just before Jcode restarted, and its result was not read. Ask about it to continue.";
