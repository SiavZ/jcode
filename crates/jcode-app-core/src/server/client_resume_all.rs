// Purpose: Launch continuations for eligible idle live sessions and report resumed and skipped sessions.
// Invariants: Recheck membership before launch and retain recovery intent when admission fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/recovered_assignment.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_03_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_resume_tests.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// └── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
//! Resume all idle live sessions through the existing reserved-turn path.
use super::*;
/// Continue every live, idle session that would auto-resume on a reload.
#[expect(
    clippy::too_many_arguments,
    reason = "resuming live sessions needs session, swarm membership, and status event state"
)]
pub(in crate::server) async fn handle_resume_all_sessions(
    id: u64,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm_state: Option<&SwarmState>,
) {
    // Headless workers own a server Agent, not a live client attachment.
    let live_session_ids: Vec<String> = {
        let members = swarm_members.read().await;
        members
            .iter()
            .filter(|(_, member)| crate::server::live_turn::member_accepts_automatic_turn(member))
            .map(|(session_id, _)| session_id.clone())
            .collect()
    };

    let mut resumed_sessions: Vec<String> = Vec::new();
    let mut skipped = 0usize;

    for session_id in live_session_ids {
        // Only act on idle sessions; a busy session is already making progress.
        // The shared reservation rechecks status and pending provider waits.
        let Some(agent_guard) =
            crate::server::live_turn::idle_live_agent(&session_id, sessions, swarm_members).await
        else {
            skipped += 1;
            continue;
        };

        if !crate::server::live_turn::live_session_owes_continuation(&agent_guard) {
            drop(agent_guard);
            skipped += 1;
            continue;
        }

        let publication = crate::server::swarm::begin_turn_publication(&session_id).await;
        let reminder =
            match crate::server::reload_recovery::pending_directive_for_session(&session_id) {
                Ok(Some(directive)) => directive.continuation_message,
                _ => {
                    crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
                }
            };
        let display_name = agent_guard
            .session_short_name()
            .map(str::to_string)
            .unwrap_or_else(|| session_id[..8.min(session_id.len())].to_string());

        let mut swarm = crate::server::live_turn::LiveTurnSwarmContext::new(
            swarm_members,
            swarms_by_id,
            event_history,
            event_counter,
            swarm_event_tx,
        );
        if let Some(state) = swarm_state {
            swarm.recovery_swarm = Some(state.clone());
            swarm.recovered_assignment =
                crate::server::recovered_assignment::RecoveredAssignment::capture(
                    &session_id,
                    state,
                )
                .await;
        }
        if !swarm_members
            .read()
            .await
            .get(&session_id)
            .is_some_and(crate::server::live_turn::member_accepts_automatic_turn)
        {
            skipped += 1;
            continue;
        }
        // Keep the recovery intent pending until the turn actually starts, so a
        // rejected launch leaves it for the next recovery attempt.
        if !crate::server::live_turn::spawn_tracked_live_turn_with_publication(
            &session_id,
            agent_guard,
            crate::server::live_turn::LiveTurnInput {
                message: String::new(),
                images: Vec::new(),
                inline_html: false,
                system_reminder: Some(reminder.clone()),
                display_role: Some(crate::session::StoredDisplayRole::System),
                status_detail: Some("resuming interrupted session".to_string()),
            },
            swarm,
            publication,
        )
        .await
        {
            skipped += 1;
            continue;
        }
        // Best-effort: record that the durable recovery intent was delivered.
        if let Err(error) = crate::server::reload_recovery::mark_delivered_if_matching_continuation(
            &session_id,
            &reminder,
            "resume_all_sessions",
        ) {
            crate::logging::warn(&format!(
                "resume_all_sessions: failed to mark recovery intent delivered for {}: {}",
                session_id, error
            ));
        }

        resumed_sessions.push(display_name);
    }

    let resumed = resumed_sessions.len();
    let message = if resumed == 0 {
        "No interrupted sessions to resume. All live sessions are idle or already complete."
            .to_string()
    } else if resumed == 1 {
        format!("Resuming 1 interrupted session: {}.", resumed_sessions[0])
    } else {
        format!(
            "Resuming {} interrupted sessions: {}.",
            resumed,
            resumed_sessions.join(", ")
        )
    };

    crate::logging::info(&format!(
        "resume_all_sessions: resumed={} skipped={} sessions={:?}",
        resumed, skipped, resumed_sessions
    ));

    if client_event_tx
        .send(ServerEvent::ResumeAllResult {
            id,
            resumed,
            skipped,
            resumed_sessions,
            message,
        })
        .is_err()
    {
        crate::logging::debug("Resume-all response receiver closed");
    }
}
