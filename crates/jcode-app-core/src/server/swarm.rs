// Purpose: Track spawn ancestry and serialize turn start, replacement and terminal publication by session.
// Invariants: Guard cyclic parent links and recheck publication identity after locking. Never wait for a turn under the registry lock.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/departure.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm/plans.rs
// ├── crates/jcode-app-core/src/server/swarm/progress.rs
// ├── crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-app-core/src/server/swarm/retention.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message/redaction.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_progress.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_targets.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_rename.rs
// ├── crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/plan_changes.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/progress_publication.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/coordination.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_sync/plan.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/publication.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/swarm_publication_replacement_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
use super::state::{MAX_EVENT_HISTORY, fanout_session_event};
use super::{SwarmEvent, SwarmEventType, SwarmMember, SwarmState, VersionedPlan};
use crate::protocol::{NotificationType, ServerEvent};
use jcode_swarm_core::{completion_notification_with_lane_plan, normalize_completion_report};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock, broadcast};

/// Maximum number of live members (agents) in a single swarm. Re-exported from
/// `jcode_swarm_core` so the server, tools, and prompts all agree on the one
/// runaway-prevention cap. Swarms are root-only, one-level fan-out, and both
/// the configurable live-worker budget and this absolute cap apply.
pub(super) use jcode_swarm_core::MAX_SWARM_MEMBERS;

/// Walk the `report_back_to_session_id` chain upward from `session_id`,
/// returning the list of ancestor session ids (parent first, root last).
///
/// The spawner/parent edge is encoded by `report_back_to_session_id`: a child
/// spawned by `P` reports back to `P`. Walking that chain reconstructs the spawn
/// tree without persisting a separate parent field. Cycles (which should never
/// happen) are guarded against with a visited set.
pub(super) fn swarm_ancestors(
    members: &HashMap<String, SwarmMember>,
    session_id: &str,
) -> Vec<String> {
    let mut ancestors = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(session_id.to_string());
    let mut current = session_id.to_string();
    while let Some(parent) = members
        .get(&current)
        .and_then(|member| member.report_back_to_session_id.clone())
    {
        if parent == current || !visited.insert(parent.clone()) {
            break;
        }
        ancestors.push(parent.clone());
        current = parent;
    }
    ancestors
}

/// Depth of `session_id` in the spawn tree: number of ancestors reachable via
/// the report-back chain. Root coordinators (no report-back owner) are depth 0.
///
/// Test-only: the spawn tree no longer enforces a depth cap, so production code
/// does not consult depth. Kept (behind `cfg(test)`) because the spawn-tree tests
/// assert ancestor-chain depth directly.
#[cfg(test)]
pub(super) fn swarm_spawn_depth(members: &HashMap<String, SwarmMember>, session_id: &str) -> u32 {
    swarm_ancestors(members, session_id).len() as u32
}

/// True when `ancestor` is `session_id` itself or any transitive spawner of it.
/// Used to decide whether a requester may manage (stop/control) a target: an
/// agent owns its entire spawned subtree.
pub(super) fn swarm_is_self_or_ancestor(
    members: &HashMap<String, SwarmMember>,
    ancestor: &str,
    session_id: &str,
) -> bool {
    ancestor == session_id
        || swarm_ancestors(members, session_id)
            .iter()
            .any(|candidate| candidate == ancestor)
}

/// Members spawned by `session_id`, directly or transitively.
pub(super) fn swarm_descendants(
    members: &HashMap<String, SwarmMember>,
    session_id: &str,
) -> Vec<String> {
    let mut descendants: Vec<String> = members
        .keys()
        .filter(|candidate| {
            candidate.as_str() != session_id
                && swarm_ancestors(members, candidate)
                    .iter()
                    .any(|ancestor| ancestor == session_id)
        })
        .cloned()
        .collect();
    descendants.sort();
    descendants
}

/// Fire the cancel signal of every turn `session_id` is currently running.
/// Returns how many were fired.
///
/// `swarm stop` removes the worker's session entry and swarm membership. A
/// worker that was mid-turn kept its own `Arc<Agent>` and went on generating
/// and writing files for minutes, with no handle left to stop it by.
#[cfg(test)]
pub(super) fn cancel_active_turns(session_id: &str) -> usize {
    let signals = crate::turn_cancel_registry::active_turn_signals(session_id);
    for signal in &signals {
        signal.fire();
    }
    if !signals.is_empty() {
        crate::logging::info(&format!(
            "SWARM_STOP_CANCELLED_ACTIVE_TURNS session={session_id} fired={}",
            signals.len()
        ));
    }
    signals.len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TurnPublicationState {
    Running,
    Cancelled,
    Finished,
    Superseded,
}

#[path = "swarm_turn_cancel.rs"]
mod turn_cancel;
pub(super) use turn_cancel::{
    cancel_session_turn, cancel_session_turn_with, cancel_spawned_descendant_turns, stop_not_saved,
};
pub(super) struct TurnPublication {
    session_id: String,
    state: Mutex<TurnPublicationState>,
    pub(super) cancelled: tokio_util::sync::CancellationToken,
}

type TurnPublications = HashMap<String, std::sync::Weak<TurnPublication>>;
static TURN_PUBLICATIONS: OnceLock<Mutex<TurnPublications>> = OnceLock::new();

pub(super) async fn begin_turn_publication(session_id: &str) -> Arc<TurnPublication> {
    let publication = Arc::new(TurnPublication {
        session_id: session_id.to_string(),
        state: Mutex::new(TurnPublicationState::Running),
        cancelled: tokio_util::sync::CancellationToken::new(),
    });
    loop {
        let previous = {
            let mut turns = TURN_PUBLICATIONS.get_or_init(Mutex::default).lock().await;
            turns.retain(|_, turn| turn.strong_count() > 0);
            match turns.get(session_id).and_then(std::sync::Weak::upgrade) {
                Some(previous) => previous,
                None => {
                    turns.insert(session_id.to_string(), Arc::downgrade(&publication));
                    return publication;
                }
            }
        };
        // Never wait on one turn while holding the process-wide registry.
        // Recheck identity after locking so simultaneous replacements cannot
        // leave two generations believing they own terminal publication.
        let mut state = previous.state.lock().await;
        let mut turns = TURN_PUBLICATIONS.get_or_init(Mutex::default).lock().await;
        if !turns
            .get(session_id)
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|current| Arc::ptr_eq(&current, &previous))
        {
            continue;
        }
        *state = TurnPublicationState::Superseded;
        previous.cancelled.cancel();
        turns.insert(session_id.to_string(), Arc::downgrade(&publication));
        return publication;
    }
}

async fn turn_publication_for(session_id: &str) -> Option<Arc<TurnPublication>> {
    TURN_PUBLICATIONS
        .get_or_init(Mutex::default)
        .lock()
        .await
        .get(session_id)
        .and_then(std::sync::Weak::upgrade)
}

impl TurnPublication {
    pub(super) async fn publish_start<F: std::future::Future<Output = ()>>(
        &self,
        start: F,
    ) -> bool {
        let state = self.state.lock().await;
        if *state != TurnPublicationState::Running {
            return false;
        }
        start.await;
        true
    }

    /// Reserve cancellation ownership before polling the agent. A cascade
    /// between accepting the turn and registering its inner streaming guard
    /// must either prevent the future from starting or reach this signal.
    pub(super) async fn run<F: std::future::Future>(
        &self,
        signal: jcode_agent_runtime::InterruptSignal,
        turn: F,
    ) -> Option<F::Output> {
        let state = self.state.lock().await;
        if *state != TurnPublicationState::Running {
            return None;
        }
        let active = crate::turn_cancel_registry::register_active_turn(&self.session_id, signal);
        drop(state);
        let result = turn.await;
        drop(active);
        Some(result)
    }

    /// Execute the actual status/event completion path exactly once, and only
    /// while this generation still owns an uncancelled turn.
    pub(super) async fn complete<F: std::future::Future<Output = ()>>(&self, completion: F) {
        let mut state = self.state.lock().await;
        if *state != TurnPublicationState::Running {
            return;
        }
        completion.await;
        *state = TurnPublicationState::Finished;
    }
}

#[cfg(test)]
#[path = "swarm_cascade_tests.rs"]
mod swarm_cascade_tests;

#[cfg(test)]
#[path = "swarm_completion_tests.rs"]
mod swarm_completion_tests;

#[path = "swarm_hooks.rs"]
pub(super) mod swarm_hooks;

mod departure;
mod inline;
mod plans;
mod progress;
mod restart_notice;
mod retention;
mod status_broadcast;

pub(super) use departure::remove_session_from_swarm;
pub(super) use inline::*;
pub(super) use plans::*;
pub(super) use progress::*;
#[cfg(test)]
use restart_notice::member_awaits_unrestored_notice;
pub(super) use restart_notice::notify_owner_of_unrestored_idle_workers;
pub(super) use retention::*;
#[cfg(test)]
use status_broadcast::broadcast_swarm_status_now;
pub(super) use status_broadcast::{broadcast_swarm_status, monitor_wait_status};

/// Set a member's stable task label, derived from its spawn prompt or task
/// assignment. Unlike `detail` (transient status text), the label survives
/// status churn so UIs can always answer "what was this agent for?". A later
/// assignment overwrites the label: the member is now doing that task.
pub(super) async fn set_member_task_label(
    session_id: &str,
    task_text: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    let Some(label) = jcode_swarm_core::derive_swarm_task_label(task_text)
        .map(|label| crate::message::redact_preview_secrets(&label))
    else {
        return;
    };
    let mut members = swarm_members.write().await;
    if let Some(member) = members.get_mut(session_id) {
        member.task_label = Some(label);
    }
}

#[path = "swarm_event_history.rs"]
mod swarm_event_history;
use swarm_event_history::log_swarm_lifecycle;
pub(super) use swarm_event_history::{record_swarm_event, record_swarm_event_for_session};

#[path = "swarm_status.rs"]
mod swarm_status;
pub(super) use swarm_status::{
    settle_quiet_member_turn, update_member_status, update_member_status_if,
    update_member_status_with_report, update_member_status_with_report_tldr,
};

#[path = "swarm_text.rs"]
mod text;
#[cfg(test)]
use text::parse_swarm_tasks;
pub(super) use text::truncate_detail;

#[cfg(test)]
#[path = "swarm_tests.rs"]
mod tests;
