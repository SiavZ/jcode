// Purpose: Resolve immediate member waits or attach the caller to a durable foreground or background watch.
// Invariants: Prefer current statuses over stale completions, reuse the original deadline and persist delivery upgrades before replying.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-protocol/src/comm_format.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_any.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_background_expired.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_cache_freshness.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_dependencies.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_disconnect.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_explicit_stop.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_lagged.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_late_joiners.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_reload_deadline.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_reload_final.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_upgrade_background.rs
// ├── crates/jcode-app-core/src/server/lightweight_work.rs
// └── crates/jcode-app-core/src/server/maintenance.rs
use super::await_members_state::{
    PersistedAwaitMembersState, all_pending_await_members_including_expired, ensure_pending_state,
    load_state, persist_final_response, request_key, save_state,
};
use super::{AwaitMembersRuntime, SwarmEvent, SwarmMember};
use crate::bus::{Bus, BusEvent, SwarmAwaitCompleted, UiActivity};
use crate::protocol::{AwaitedMemberStatus, ServerEvent, format_comm_awaited_members_with_reports};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{RwLock, broadcast, mpsc};

mod status;
mod watcher;
#[cfg(test)]
pub(super) use status::terminal_status_label;
pub(super) use status::{
    awaited_member_statuses, completion_mode, deadline_to_instant, mode_satisfied, mode_summary,
    timeout_summary,
};
use status::{current_peer_ids, short_member_name};
use watcher::finalize_await;
pub(super) use watcher::{
    respond_to_waiters, resume_background_awaits, spawn_or_resume_await_members,
};

pub(super) struct CommAwaitMembersContext<'a> {
    pub client_event_tx: &'a mpsc::UnboundedSender<ServerEvent>,
    pub swarm_members: &'a Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub swarms_by_id: &'a Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub swarm_event_tx: &'a broadcast::Sender<SwarmEvent>,
    pub await_members_runtime: &'a AwaitMembersRuntime,
}

#[expect(
    clippy::too_many_arguments,
    reason = "await request carries protocol fields plus delivery flags; grouping would churn many call sites"
)]
pub(super) async fn handle_comm_await_members(
    id: u64,
    req_session_id: String,
    target_status: Vec<String>,
    requested_ids: Vec<String>,
    mode: Option<String>,
    timeout_secs: Option<u64>,
    background: bool,
    notify: bool,
    wake: bool,
    ctx: CommAwaitMembersContext<'_>,
) {
    let swarm_id = {
        let members = ctx.swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };

    if let Some(swarm_id) = swarm_id {
        let key = request_key(
            &req_session_id,
            &swarm_id,
            &requested_ids,
            &target_status,
            mode.as_deref(),
        );
        let mut persisted = load_state(&key);

        let initial_statuses = awaited_member_statuses(
            &req_session_id,
            &swarm_id,
            &requested_ids,
            &target_status,
            ctx.swarm_members,
            ctx.swarms_by_id,
        )
        .await;

        if let Some(final_response) = persisted
            .as_ref()
            .and_then(|state| state.final_response.clone())
        {
            // The key identifies a wait predicate, not a worker attempt. A
            // failed worker can complete later while both statuses satisfy it.
            // Replay only when no current member is available after reload or
            // cleanup; otherwise the fresh rows below own statuses and reports.
            let current_members_unavailable = initial_statuses
                .iter()
                .all(|member| member.status == "unknown");
            // A durable result can outlive its runtime members. Legacy waits
            // also marked unknown workers done, which is not completion proof.
            let known_done = final_response
                .members
                .iter()
                .filter(|member| member.status != "unknown" && member.done)
                .count();
            let cached_completion_is_known = !final_response.completed
                || known_done > 0
                    && (completion_mode(mode.as_deref()) == "any"
                        || known_done == final_response.members.len());
            if current_members_unavailable && cached_completion_is_known {
                let _ = ctx
                    .client_event_tx
                    .send(ServerEvent::CommAwaitMembersResponse {
                        id,
                        completed: final_response.completed,
                        members: final_response.members,
                        summary: final_response.summary,
                        background_started: false,
                    });
                return;
            }

            persisted = None;
        }

        if initial_statuses.is_empty() {
            let _ = ctx
                .client_event_tx
                .send(ServerEvent::CommAwaitMembersResponse {
                    id,
                    completed: true,
                    members: vec![],
                    summary: "No other members in swarm to wait for.".to_string(),
                    background_started: false,
                });
            return;
        }

        // Already satisfied right now: answer inline regardless of background
        // mode. There is nothing to wait for, so the agent should get the
        // result immediately instead of a "watching in background" stub.
        if mode_satisfied(&initial_statuses, mode.as_deref()) {
            let summary = mode_summary(&initial_statuses, mode.as_deref());
            let _ = ctx
                .client_event_tx
                .send(ServerEvent::CommAwaitMembersResponse {
                    id,
                    completed: true,
                    members: initial_statuses,
                    summary,
                    background_started: false,
                });
            return;
        }

        let requested_deadline = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
            + Duration::from_secs(timeout_secs.unwrap_or(3600)).as_millis() as u64;
        let mut state = persisted.unwrap_or_else(|| {
            ensure_pending_state(
                &key,
                &req_session_id,
                &swarm_id,
                &requested_ids,
                &target_status,
                mode.as_deref(),
                requested_deadline,
                background,
                notify,
                wake,
            )
        });

        // When reusing a persisted pending state (e.g. a resumed call after
        // reload, or a duplicate request), let the latest call's delivery prefs
        // win so the watcher and tool response stay in sync. The deadline is
        // intentionally preserved from the original request.
        if state.background != background || state.notify != notify || state.wake != wake {
            state.background = background;
            state.notify = notify;
            state.wake = wake;
            save_state(&state);
        }

        let already_expired = state.deadline_unix_ms
            <= SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
        // A completed generation may still be draining socket waiters while
        // this new one starts. Never share runtime ownership between them.
        let runtime_key = state.dependency_id();

        // Background mode: hand off to a detached watcher and answer the tool
        // immediately so the requesting turn stays responsive. Completion is
        // delivered later via notify/wake.
        if background {
            let dependency_id = state.dependency_id();
            if already_expired {
                let summary = timeout_summary(&initial_statuses);
                finalize_await(
                    ctx.await_members_runtime,
                    &state,
                    false,
                    initial_statuses.clone(),
                    summary.clone(),
                )
                .await;
                // Answer the requesting tool call directly: no waiter was
                // registered for this request (waiters are only added in the
                // blocking branch), so without this the socket call would hang
                // until its client-side timeout.
                let _ = ctx
                    .client_event_tx
                    .send(ServerEvent::CommAwaitMembersResponse {
                        id,
                        completed: false,
                        members: initial_statuses,
                        summary,
                        background_started: false,
                    });
                return;
            }

            if ctx
                .await_members_runtime
                .mark_active_if_new(&runtime_key)
                .await
            {
                publish_await_started_card(&state, &initial_statuses);
                spawn_or_resume_await_members(
                    state,
                    req_session_id,
                    &initial_statuses,
                    ctx.swarm_members.clone(),
                    ctx.swarms_by_id.clone(),
                    ctx.swarm_event_tx.clone(),
                    ctx.await_members_runtime.clone(),
                )
                .await;
            }

            let summary = format!(
                "{}\n\nDependency ID: `{dependency_id}`. Set todo.waiting_on to [\"{dependency_id}\"] for work that must wait. It blocks only while this await is pending and releases on completion or timeout, including across reloads.",
                background_started_summary(&initial_statuses, mode.as_deref(), wake)
            );
            let _ = ctx
                .client_event_tx
                .send(ServerEvent::CommAwaitMembersResponse {
                    id,
                    completed: false,
                    members: initial_statuses,
                    summary,
                    background_started: true,
                });
            return;
        }

        // Blocking mode: register a socket waiter that the watcher resolves.
        ctx.await_members_runtime
            .add_waiter(&runtime_key, id, ctx.client_event_tx)
            .await;

        if already_expired {
            let summary = timeout_summary(&initial_statuses);
            let _ =
                persist_final_response(&state, false, initial_statuses.clone(), summary.clone());
            respond_to_waiters(
                ctx.await_members_runtime,
                &runtime_key,
                false,
                initial_statuses,
                summary,
            )
            .await;
            return;
        }

        if ctx
            .await_members_runtime
            .mark_active_if_new(&runtime_key)
            .await
        {
            spawn_or_resume_await_members(
                state,
                req_session_id,
                &initial_statuses,
                ctx.swarm_members.clone(),
                ctx.swarms_by_id.clone(),
                ctx.swarm_event_tx.clone(),
                ctx.await_members_runtime.clone(),
            )
            .await;
        }
    } else {
        let _ = ctx.client_event_tx.send(ServerEvent::Error {
            id,
            message: "Not in a swarm. Use a git repository to enable swarm features.".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
    }
}

/// One-line summary returned to the tool when a wait is handed off to a
/// background watcher.
fn background_started_summary(
    member_statuses: &[AwaitedMemberStatus],
    mode: Option<&str>,
    wake: bool,
) -> String {
    let pending: Vec<String> = member_statuses
        .iter()
        .filter(|member| !member.done)
        .map(short_member_name)
        .collect();
    let scope = match completion_mode(mode) {
        "any" => "any of",
        _ => "all of",
    };
    let delivery = if wake {
        "You'll be woken with the result when it resolves."
    } else {
        "A notification will appear when it resolves."
    };
    if pending.is_empty() {
        format!("Watching swarm members in the background. {}", delivery)
    } else {
        format!(
            "Watching {} {} in the background. {}",
            scope,
            pending.join(", "),
            delivery
        )
    }
}

/// Emit a swarm-flavored "await started" activity card so attached clients show
/// that a background watcher is now running for this session.
fn publish_await_started_card(
    state: &PersistedAwaitMembersState,
    member_statuses: &[AwaitedMemberStatus],
) {
    if !state.notify {
        return;
    }
    let pending: Vec<String> = member_statuses
        .iter()
        .filter(|member| !member.done)
        .map(short_member_name)
        .collect();
    let watching = if pending.is_empty() {
        "swarm members".to_string()
    } else {
        pending.join(", ")
    };
    Bus::global().publish(BusEvent::UiActivity(UiActivity::background(
        Some(state.session_id.clone()),
        format!(
            "🐝 **Swarm await started** · watching `{}`\n\nJcode is waiting for these members in the background and will report back when they finish.",
            watching
        ),
        Some(format!("Swarm await started · {}", watching)),
    )));
}
