// Purpose: Tell owners which idle headless workers could not be restored after restart.
// Invariants: Exclude pending recoveries. Mark notice delivery only after the model-facing interrupt is accepted.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// └── crates/jcode-app-core/src/server/swarm_owner_tests.rs
use super::super::persist_swarm_state_for;
use super::*;

/// Whether `member` is an idle headless worker a restart stopped and whose
/// owner has not yet been told (issue #1651).
pub(super) fn member_awaits_unrestored_notice(member: &SwarmMember) -> bool {
    member.is_headless
        && member.status == "stopped"
        && member.detail.as_deref().is_some_and(|detail| {
            detail.contains(super::super::swarm_persistence::IDLE_WORKER_NOT_RESTORED_NOTE)
                && !detail.contains(super::super::swarm_persistence::OWNER_NOTIFIED_NOTE)
        })
        // Shutdown can leave a ready snapshot even for work that has a durable
        // continuation. Startup will restore that worker, so don't tell its
        // coordinator it had no work in flight and needs replacing.
        && !super::super::reload_recovery::has_pending_for_session(&member.session_id)
}

/// Tell `owner_session_id` about idle headless workers that the last server
/// restart stopped (issue #1651).
///
/// No headless process survives a restart, so an idle worker loads as
/// `stopped`. A TUI member re-marks itself ready on subscribe, but a headless
/// worker has nothing to re-attach, so without this its coordinator only
/// learns it is gone by polling the member list. Called when a session attaches
/// (subscribe or resume): workers that report back to it, or whose swarm it
/// coordinates, are listed in one model-facing interrupt and a best-effort UI
/// notification. Acknowledge only accepted model delivery, so an unavailable
/// owner can retry on reconnect. Returns the number of workers reported.
pub(in crate::server) async fn notify_owner_of_unrestored_idle_workers(
    owner_session_id: &str,
    swarm_state: &SwarmState,
    sessions: &super::super::SessionAgents,
    soft_interrupt_queues: &super::super::SessionInterruptQueues,
) -> usize {
    // Concurrent subscribe/resume requests must not both observe an unnotified
    // worker before either has queued its interrupt. This lock is independent
    // of the swarm snapshot lock, which persistence acquires below.
    static NOTICE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _notice_guard = NOTICE_LOCK.lock().await;
    let coordinated_swarms: HashSet<String> = {
        let coordinators = swarm_state.coordinators.read().await;
        coordinators
            .iter()
            .filter(|(_, coordinator)| coordinator.as_str() == owner_session_id)
            .map(|(swarm_id, _)| swarm_id.clone())
            .collect()
    };
    let (owner_name, reported) = {
        let members = swarm_state.members.read().await;
        let owner_name = members
            .get(owner_session_id)
            .and_then(|member| member.friendly_name.clone());
        let mut reported: Vec<(String, String, Option<String>)> = Vec::new();
        for member in members.values() {
            if member.session_id == owner_session_id || !member_awaits_unrestored_notice(member) {
                continue;
            }
            let owned_by_report_back =
                member.report_back_to_session_id.as_deref() == Some(owner_session_id);
            let owned_by_coordination = member.report_back_to_session_id.is_none()
                && member
                    .swarm_id
                    .as_ref()
                    .is_some_and(|swarm_id| coordinated_swarms.contains(swarm_id));
            if !(owned_by_report_back || owned_by_coordination) {
                continue;
            }
            reported.push((
                member.session_id.clone(),
                member
                    .friendly_name
                    .clone()
                    .unwrap_or_else(|| member.session_id.clone()),
                member.swarm_id.clone(),
            ));
        }
        reported.sort();
        (owner_name, reported)
    };
    if reported.is_empty() {
        return 0;
    }

    let names = reported
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let count = reported.len();
    let message = if count == 1 {
        format!(
            "Idle headless worker {names} was stopped by the server restart and not restored. \
             It had no work in flight. Spawn a replacement if you still need it."
        )
    } else {
        format!(
            "{count} idle headless workers were stopped by the server restart and not restored: {names}. \
             They had no work in flight. Spawn replacements if you still need them."
        )
    };
    if !super::super::queue_soft_interrupt_for_session(
        owner_session_id,
        message.clone(),
        false,
        jcode_agent_runtime::SoftInterruptSource::System,
        soft_interrupt_queues,
        sessions,
    )
    .await
    {
        return 0;
    }
    {
        let mut members = swarm_state.members.write().await;
        for (session_id, _, _) in &reported {
            if let Some(member) = members.get_mut(session_id)
                && member_awaits_unrestored_notice(member)
            {
                member.detail = Some(format!(
                    "{} ({})",
                    member.detail.as_deref().unwrap_or_default(),
                    super::super::swarm_persistence::OWNER_NOTIFIED_NOTE
                ));
            }
        }
    }
    crate::logging::info(&format!(
        "Notifying {owner_session_id} of {count} idle headless worker(s) not restored after restart: {names}"
    ));
    let (first_session, _, _) = &reported[0];
    let _ = fanout_session_event(
        &swarm_state.members,
        owner_session_id,
        ServerEvent::Notification {
            from_session: first_session.clone(),
            from_name: owner_name,
            notification_type: NotificationType::Message {
                scope: Some("swarm".to_string()),
                channel: None,
                tldr: Some(format!(
                    "{count} idle worker{} not restored after restart",
                    if count == 1 { "" } else { "s" }
                )),
            },
            message,
        },
    )
    .await;

    let swarms: HashSet<String> = reported
        .iter()
        .filter_map(|(_, _, swarm_id)| swarm_id.clone())
        .collect();
    for swarm_id in swarms {
        persist_swarm_state_for(&swarm_id, swarm_state).await;
        broadcast_swarm_status(&swarm_id, &swarm_state.members, &swarm_state.swarms_by_id).await;
    }
    count
}
