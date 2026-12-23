// Purpose: Watch roster changes, finalize waits and restore pending background work after restart.
// Invariants: Recheck the generation and delivery flags, persist before waking waiters and coalesce recovered notifications per requester.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-protocol/src/comm_format.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_dependencies.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_recovery_spam.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/await_resume_expired.rs
use super::*;
use crate::server::state::send_event_to_targets;

pub(in crate::server) async fn respond_to_waiters(
    runtime: &AwaitMembersRuntime,
    key: &str,
    completed: bool,
    members: Vec<AwaitedMemberStatus>,
    summary: String,
) {
    for (request_id, client_event_tx) in runtime.take_waiters(key).await {
        send_event_to_targets(
            [&client_event_tx],
            ServerEvent::CommAwaitMembersResponse {
                id: request_id,
                completed,
                members: members.clone(),
                summary: summary.clone(),
                background_started: false,
            },
        );
    }
    runtime.clear_active(key).await;
}

/// Build the swarm-flavored completion notification body delivered to the
/// requesting agent when a backgrounded await finishes. Reuses the same
/// member-status + completion-report rendering as the blocking tool result so
/// the agent sees consistent output whether it waited inline or in the
/// background.
fn background_completion_notification(
    completed: bool,
    summary: &str,
    members: &[AwaitedMemberStatus],
) -> String {
    let reports = HashMap::new();
    let body = format_comm_awaited_members_with_reports(completed, summary, members, &reports);
    format!("🐝 **Swarm await finished**\n\n{}", body)
}

/// Reload the latest persisted pending state for `state.key`, if any. Delivery
/// prefs (background/notify/wake) can be updated by duplicate requests after a
/// watcher captured its own copy at spawn, so re-reading before exit/finalize
/// keeps the watcher in sync with what the requesting tool was last told.
fn refresh_pending_state(state: &PersistedAwaitMembersState) -> Option<PersistedAwaitMembersState> {
    load_state(&state.key).filter(|current| {
        current.created_at_unix_ms == state.created_at_unix_ms && current.is_pending()
    })
}

/// Persist the terminal result, reply to any blocking socket waiters, and, when
/// the await was started in background mode, publish a `SwarmAwaitCompleted`
/// bus event so the server's bus monitor can wake/notify the requesting agent
/// the same way background tasks do.
pub(super) async fn finalize_await(
    runtime: &AwaitMembersRuntime,
    state: &PersistedAwaitMembersState,
    completed: bool,
    members: Vec<AwaitedMemberStatus>,
    summary: String,
) {
    if let Some(event) = finish_await(runtime, state, completed, members, summary).await {
        Bus::global().publish(BusEvent::SwarmAwaitCompleted(event));
    }
}

/// Finalize durably before delivery. Recovery can combine newly finalized
/// results without replaying one notification/wake per historical wait.
async fn finish_await(
    runtime: &AwaitMembersRuntime,
    state: &PersistedAwaitMembersState,
    completed: bool,
    members: Vec<AwaitedMemberStatus>,
    summary: String,
) -> Option<SwarmAwaitCompleted> {
    let _activity = crate::runtime_activity::global()
        .enter_session(&state.session_id)
        .await;
    // Deliver with the latest persisted prefs: a duplicate request may have
    // changed background/notify/wake after the caller captured this copy.
    let state = refresh_pending_state(state).unwrap_or_else(|| state.clone());
    let (state, newly_finalized) =
        persist_final_response(&state, completed, members.clone(), summary.clone());

    let event = if newly_finalized && state.background && (state.notify || state.wake) {
        let notification = background_completion_notification(completed, &summary, &members);
        Some(SwarmAwaitCompleted {
            session_id: state.session_id.clone(),
            completed,
            summary: summary.clone(),
            notification,
            notify: state.notify,
            wake: state.wake,
        })
    } else {
        None
    };

    let Some(result) = state.final_response.as_ref() else {
        crate::logging::error(&format!(
            "Await {} has no final response after finalization",
            state.dependency_id()
        ));
        // Even a violated finalization invariant must release socket waiters.
        respond_to_waiters(
            runtime,
            &state.dependency_id(),
            false,
            members,
            "Await finalization failed: no terminal response was produced".to_string(),
        )
        .await;
        return None;
    };
    respond_to_waiters(
        runtime,
        &state.dependency_id(),
        result.completed,
        result.members.clone(),
        result.summary.clone(),
    )
    .await;
    event
}

pub(in crate::server) async fn spawn_or_resume_await_members(
    state: PersistedAwaitMembersState,
    req_session_id: String,
    initial_members: &[AwaitedMemberStatus],
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_event_tx: broadcast::Sender<SwarmEvent>,
    await_members_runtime: AwaitMembersRuntime,
) {
    let key = state.dependency_id();
    let swarm_id = state.swarm_id.clone();
    let dynamic_roster = state.requested_ids.is_empty();
    let mut requested_ids = if dynamic_roster {
        initial_members
            .iter()
            .map(|m| m.session_id.clone())
            .collect()
    } else {
        state.requested_ids.clone()
    };
    let target_status = state.target_status.clone();
    let mode = state.mode.clone();

    tokio::spawn(async move {
        let mut event_rx = swarm_event_tx.subscribe();
        let deadline = deadline_to_instant(state.deadline_unix_ms);

        loop {
            // Keep members already under watch when they leave the registry,
            // without freezing out late joiners in a whole-swarm await.
            if dynamic_roster {
                requested_ids
                    .extend(current_peer_ids(&req_session_id, &swarm_id, &swarms_by_id).await);
                requested_ids.sort();
                requested_ids.dedup();
            }
            let member_statuses = awaited_member_statuses(
                &req_session_id,
                &swarm_id,
                &requested_ids,
                &target_status,
                &swarm_members,
                &swarms_by_id,
            )
            .await;

            // Empty membership during startup is not successful completion.
            if !member_statuses.is_empty() && mode_satisfied(&member_statuses, mode.as_deref()) {
                let summary = mode_summary(&member_statuses, mode.as_deref());
                finalize_await(
                    &await_members_runtime,
                    &state,
                    true,
                    member_statuses,
                    summary,
                )
                .await;
                return;
            }

            // Blocking waits stop watching once every socket waiter has
            // disconnected. Background watchers have no socket waiter, so they
            // keep running until they resolve or hit the deadline, delivering
            // the result via notify/wake. Re-read the persisted prefs here: a
            // duplicate request may have upgraded this wait to background mode
            // after this watcher was spawned with a blocking-state copy.
            let is_background = refresh_pending_state(&state)
                .map(|latest| latest.background)
                .unwrap_or(state.background);
            if !is_background && await_members_runtime.retain_open_waiters(&key).await == 0 {
                await_members_runtime.clear_active(&key).await;
                return;
            }

            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    let summary = timeout_summary(&member_statuses);
                    finalize_await(&await_members_runtime, &state, false, member_statuses, summary).await;
                    return;
                }
                event = event_rx.recv() => {
                    match event {
                        Ok(event) => {
                            if event.swarm_id.as_deref() != Some(swarm_id.as_str()) {
                                continue;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            // Dropped events are recoverable: the loop re-reads
                            // member statuses from shared state at the top, so
                            // just keep watching instead of orphaning the wait.
                            crate::logging::info(&format!(
                                "await_members watcher lagged by {} swarm events; re-checking statuses",
                                n
                            ));
                            continue;
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            await_members_runtime.clear_active(&key).await;
                            return;
                        }
                    }
                }
            }
        }
    });
}

/// Re-spawn detached watchers for every pending background `await_members`
/// state after a server (re)start. Blocking waits are intentionally skipped:
/// their requesting tool call is parked on a socket that no longer exists, and
/// the agent is told to rerun the wait after reload. Background waits, by
/// contrast, deliver via notify/wake, so they can resume transparently.
pub(in crate::server) async fn resume_background_awaits(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    await_members_runtime: &AwaitMembersRuntime,
) {
    let pending: Vec<PersistedAwaitMembersState> = all_pending_await_members_including_expired()
        .into_iter()
        .filter(|state| state.background)
        .collect();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64;

    let mut resumed = 0usize;
    let mut expired = 0usize;
    let mut recovered: HashMap<String, Vec<(SwarmAwaitCompleted, Vec<AwaitedMemberStatus>)>> =
        HashMap::new();
    for state in pending {
        // Deadline passed while the server was down: the wait can never
        // resolve, so finalize it as a timeout now so the promised
        // notify/wake still fires instead of the await silently vanishing.
        if state.deadline_unix_ms <= now_ms {
            let member_statuses = awaited_member_statuses(
                &state.session_id,
                &state.swarm_id,
                &state.requested_ids,
                &state.target_status,
                swarm_members,
                swarms_by_id,
            )
            .await;
            let (completed, summary) = if !member_statuses.is_empty()
                && mode_satisfied(&member_statuses, state.mode.as_deref())
            {
                (true, mode_summary(&member_statuses, state.mode.as_deref()))
            } else {
                (false, timeout_summary(&member_statuses))
            };
            if let Some(mut event) = finish_await(
                await_members_runtime,
                &state,
                completed,
                member_statuses.clone(),
                summary,
            )
            .await
            {
                // Missing workers after restart are not actionable new reports.
                // Keep the promised UI notice, but do not revive an idle agent
                // just to explain that historical workers are no longer known.
                if member_statuses
                    .iter()
                    .all(|member| member.status == "unknown")
                {
                    event.wake = false;
                }
                recovered
                    .entry(state.session_id.clone())
                    .or_default()
                    .push((event, member_statuses));
            }
            expired += 1;
            continue;
        }

        let key = state.dependency_id();
        if await_members_runtime.mark_active_if_new(&key).await {
            let req_session_id = state.session_id.clone();
            spawn_or_resume_await_members(
                state,
                req_session_id,
                &[],
                swarm_members.clone(),
                swarms_by_id.clone(),
                swarm_event_tx.clone(),
                await_members_runtime.clone(),
            )
            .await;
            resumed += 1;
        }
    }

    for (session_id, results) in recovered {
        let count = results.len();
        let completed = results.iter().all(|(event, _)| event.completed);
        let notify = results.iter().any(|(event, _)| event.notify);
        let wake = results.iter().any(|(event, _)| event.wake);
        let timed_out = results.iter().filter(|(event, _)| !event.completed).count();
        let summary = format!(
            "Recovered {count} swarm wait(s) after restart: {} completed, {timed_out} timed out. Missing workers are not confirmed complete.",
            count - timed_out,
        );
        let mut members: Vec<AwaitedMemberStatus> = results
            .into_iter()
            .flat_map(|(_, members)| members)
            .collect();
        members.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        members.dedup_by(|a, b| a.session_id == b.session_id);
        let notification = background_completion_notification(completed, &summary, &members);
        Bus::global().publish(BusEvent::SwarmAwaitCompleted(SwarmAwaitCompleted {
            session_id,
            completed,
            summary,
            notification,
            notify,
            wake,
        }));
    }

    if resumed > 0 || expired > 0 {
        crate::logging::info(&format!(
            "Resumed {} background swarm await watcher(s) after startup ({} finalized as expired)",
            resumed, expired
        ));
    }
}
