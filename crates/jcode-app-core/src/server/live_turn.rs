// Purpose: Reserve turns, track swarm context and settle success, quiet replies, crashes and failures.
// Invariants: Respect lease and retry ownership. Publish terminal state and recovered assignment outcomes before release.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/live_context_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/durable_error_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/live_turn/prompts.rs
// ├── crates/jcode-app-core/src/server/live_turn/unsaved.rs
// ├── crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/server/recovered_assignment.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_member.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-app-core/src/server/background_wake_tests.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/resume_and_cancel.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/release_races.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_context_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/durable_error_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/server/live_wake_tests.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server/mobile_local_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
//! Server-initiated ("wake") turns for live sessions.
//!
//! Several server paths start a full conversation turn in a session without
//! that session's client sending a message: swarm DM/broadcast wake delivery,
//! background-task completion wakes, scheduled-task delivery, and post-reload
//! resume. Those turns must keep the same bookkeeping as client-initiated
//! turns, otherwise the swarm member status stays "ready/idle" while the agent
//! is actually streaming and attached TUIs never learn the turn finished.
//!
//! This module is the single shared implementation: it marks the member
//! `running` while the turn streams, flips it back to `ready` (with a
//! completion report) or `failed` at the end, and fans out a terminal
//! `Done`/`Error` event (id 0) so attached clients can settle the externally
//! started turn in their UI.

#[cfg(test)]
#[path = "headless_live_turn_tests.rs"]
mod headless_live_turn_tests;

#[cfg(test)]
#[path = "headless_durable_recovery_tests.rs"]
mod headless_durable_recovery_tests;

use super::{
    SwarmEvent, SwarmMember, truncate_detail, update_member_status,
    update_member_status_with_report,
};
use crate::agent::Agent;
use crate::protocol::ServerEvent;
use futures::FutureExt;
use jcode_agent_runtime::SoftInterruptMessage;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
#[cfg(test)]
use tokio::sync::Mutex;
use tokio::sync::{RwLock, broadcast};

mod eligibility;
pub(super) use eligibility::{
    idle_live_agent, live_session_owes_continuation, member_accepts_automatic_turn,
    queued_turn_waits,
};
mod execution;
mod prompts;
mod unsaved;
mod wake;
pub(super) use execution::{
    run_stranded_background_completions, spawn_stranded_background_completions_after_release,
    spawn_tracked_live_turn, spawn_tracked_live_turn_with_images,
    spawn_tracked_live_turn_with_publication,
};
pub(super) use prompts::{lock_between_turns, start_prompt, take_back_unread_prompt};
pub(super) use unsaved::keep_unsaved;
use wake::tell_unread_wakes;
pub(super) use wake::{
    run_detached_system_turn_if_idle, run_live_system_turn_if_idle, run_live_turn_if_idle,
    run_live_turn_if_idle_and,
};

/// Swarm bookkeeping handles needed to keep member status accurate around a
/// server-initiated turn.
#[derive(Clone)]
pub(super) struct LiveTurnSwarmContext {
    pub members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub event_history: Arc<RwLock<VecDeque<SwarmEvent>>>,
    pub event_counter: Arc<AtomicU64>,
    pub event_tx: broadcast::Sender<SwarmEvent>,
    pub recovered_assignment: Option<super::recovered_assignment::RecoveredAssignment>,
    pub recovery_reload_id: Option<String>,
    pub recovery_swarm: Option<super::SwarmState>,
    /// The turn names this session explicitly (a scheduled task), so it runs
    /// with no client attached. See [`eligibility::member_accepts_explicit_turn`].
    pub explicit_target: bool,
}

impl LiveTurnSwarmContext {
    pub(super) fn new(
        members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
        swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
        event_history: &Arc<RwLock<VecDeque<SwarmEvent>>>,
        event_counter: &Arc<AtomicU64>,
        event_tx: &broadcast::Sender<SwarmEvent>,
    ) -> Self {
        Self {
            members: Arc::clone(members),
            swarms_by_id: Arc::clone(swarms_by_id),
            event_history: Arc::clone(event_history),
            event_counter: Arc::clone(event_counter),
            event_tx: event_tx.clone(),
            recovered_assignment: None,
            recovery_reload_id: None,
            recovery_swarm: None,
            explicit_target: false,
        }
    }

    /// Wait until an attaching client is a member and hears its session's events.
    pub(super) async fn joined(&self, id: &str) {
        let mut tries = 0..250;
        while !self.members.read().await.contains_key(id) && tries.next().is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// Owned callback future, also usable by the restored provider-wait runner.
    pub(super) fn on_wait(
        &self,
        plan: &super::usage_limit_resume::UsageLimitResumePlan,
    ) -> futures::future::BoxFuture<'static, ()> {
        let assignment = self.recovered_assignment.clone();
        let plan = plan.clone();
        Box::pin(async move {
            if let Some(assignment) = assignment {
                assignment.on_wait(&plan).await;
            }
        })
    }
}

/// Content and presentation metadata for a server-initiated turn.
pub(super) struct LiveTurnInput {
    pub message: String,
    pub images: Vec<(String, String)>,
    pub inline_html: bool,
    pub system_reminder: Option<String>,
    /// None is a peer user prompt, with or without attachments.
    pub display_role: Option<crate::session::StoredDisplayRole>,
    pub status_detail: Option<String>,
    /// The caller id of the queued message this turn runs.
    pub delivery: Option<String>,
}

impl LiveTurnInput {
    /// A prompt a person sent from another device.
    pub fn prompt(message: &str, images: Vec<(String, String)>, inline_html: bool) -> Self {
        Self {
            message: message.to_string(),
            images,
            inline_html,
            system_reminder: None,
            display_role: None,
            status_detail: None,
            delivery: None,
        }
    }

    /// A person's prompt that waited in the queue.
    pub fn queued(message: &SoftInterruptMessage, inline_html: bool) -> Self {
        Self {
            delivery: message.client_id.clone(),
            ..Self::prompt(&message.content, message.images.clone(), inline_html)
        }
    }
}

fn reserve_live_turn(
    session_id: &str,
    agent: &Agent,
) -> Option<(
    crate::runtime_activity::ActivityReservation,
    crate::agent::TurnLease,
)> {
    let admission = crate::runtime_activity::global()
        .try_enter_session(session_id)
        .ok()?;
    Some((admission, agent.claim_server_turn().ok()?))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) async fn complete_live_turn(
    session_id: &str,
    publication: &super::swarm::TurnPublication,
    result: Result<(), (anyhow::Error, Option<u64>)>,
    completion_report: Option<String>,
    stop_reason: crate::protocol::TurnStopReason,
    event_tx: &tokio::sync::mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
) {
    finish_live_turn(
        session_id,
        publication,
        result,
        completion_report,
        false,
        stop_reason,
        event_tx,
        swarm,
    )
    .await;
}

/// `quiet`: the turn was a deliberate empty reply, so the member returns to
/// `ready` keeping its last report, and no owner is notified.
#[allow(clippy::too_many_arguments)]
pub(super) async fn finish_live_turn(
    session_id: &str,
    publication: &super::swarm::TurnPublication,
    result: Result<(), (anyhow::Error, Option<u64>)>,
    completion_report: Option<String>,
    quiet: bool,
    stop_reason: crate::protocol::TurnStopReason,
    event_tx: &tokio::sync::mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
) {
    publication
        .complete(async {
            if let Some(reload_id) = &swarm.recovery_reload_id {
                super::reload_trace::record_value(
                    reload_id,
                    if result.is_ok() {
                        "continuation_finished"
                    } else {
                        "continuation_failed"
                    },
                    serde_json::json!({
                        "session_id": session_id,
                        "source": "server_startup_headless",
                        "status": if result.is_ok() { "ready" } else { "failed" },
                        "error": result.as_ref().err().map(|(error, _)| error.to_string()),
                    }),
                );
            }
            if let Some(assignment) = &swarm.recovered_assignment {
                let error = result.as_ref().err().map(|(error, _)| error.to_string());
                assignment.complete(result.is_ok(), error.as_deref()).await;
            }
            match result {
                Ok(()) if quiet => {
                    super::swarm::settle_quiet_member_turn(
                        session_id,
                        &swarm.members,
                        &swarm.swarms_by_id,
                        Some(&swarm.event_history),
                        Some(&swarm.event_counter),
                        Some(&swarm.event_tx),
                    )
                    .await;
                    let _ = event_tx.send(ServerEvent::Done { id: 0 });
                }
                Ok(()) => {
                    update_member_status_with_report(
                        session_id,
                        "ready",
                        None,
                        completion_report,
                        &swarm.members,
                        &swarm.swarms_by_id,
                        Some(&swarm.event_history),
                        Some(&swarm.event_counter),
                        Some(&swarm.event_tx),
                    )
                    .await;
                    let _ = event_tx.send(ServerEvent::Done { id: 0 });
                }
                Err((error, retry_after_secs)) => {
                    crate::logging::error(&format!(
                        "Server-initiated turn failed for live session {}: {}",
                        session_id, error
                    ));
                    update_member_status(
                        session_id,
                        "failed",
                        Some(truncate_detail(&error.to_string(), 120)),
                        &swarm.members,
                        &swarm.swarms_by_id,
                        Some(&swarm.event_history),
                        Some(&swarm.event_counter),
                        Some(&swarm.event_tx),
                    )
                    .await;
                    let _ = event_tx.send(ServerEvent::TurnStopped {
                        reason: stop_reason,
                        message: crate::util::format_error_chain(&error),
                        provider_stop_reason: None,
                    });
                    let _ = event_tx.send(ServerEvent::Error {
                        id: 0,
                        message: crate::util::format_error_chain(&error),
                        retry_after_secs,
                        server_resumes: false,
                    });
                }
            }
            if let Some(state) = &swarm.recovery_swarm {
                let swarm_id = state
                    .members
                    .read()
                    .await
                    .get(session_id)
                    .and_then(|member| member.swarm_id.clone());
                if let Some(swarm_id) = swarm_id {
                    super::persist_swarm_state_for(&swarm_id, state).await;
                }
            } else {
                super::swarm_persistence::persist_member_lifecycle(session_id, &swarm.members)
                    .await;
            }
        })
        .await;
}

/// Catch only unwind panics. A killed process cannot emit a trustworthy event.
async fn catch_live_turn_panic<F>(turn: F) -> (anyhow::Result<()>, crate::protocol::TurnStopReason)
where
    F: std::future::Future<Output = anyhow::Result<()>>,
{
    use crate::protocol::TurnStopReason;
    match std::panic::AssertUnwindSafe(turn).catch_unwind().await {
        Ok(result) => (result, TurnStopReason::Failure),
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("unknown panic");
            (
                Err(anyhow::anyhow!("Processing task panicked: {}", message)),
                TurnStopReason::Crash,
            )
        }
    }
}

#[cfg(test)]
mod stop_reason_tests {
    use super::catch_live_turn_panic;
    use crate::protocol::TurnStopReason;

    #[tokio::test]
    async fn abnormal_stop_classifies_panics_without_parsing_error_strings() {
        let (result, reason) = catch_live_turn_panic(async { panic!("provider exploded") }).await;
        assert_eq!(reason, TurnStopReason::Crash);
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("provider exploded")
        );
        let (result, reason) = catch_live_turn_panic(async {
            Err(anyhow::anyhow!(
                "Processing task panicked: just provider text"
            ))
        })
        .await;
        assert_eq!(reason, TurnStopReason::Failure);
        assert!(result.is_err());
        assert!(catch_live_turn_panic(async { Ok(()) }).await.0.is_ok());
    }
}

#[cfg(test)]
#[path = "live_context_tests.rs"]
mod context_tests;

#[cfg(test)]
mod durable_error_tests;
