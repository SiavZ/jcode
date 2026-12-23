// Purpose: Run eligible follow-ups under the existing turn lease and publish pauses or failures.
// Invariants: Recheck durable policy, interruptions and no-replay outcomes before continuing and preserve user preferences on errors.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/interruption.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/progress.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/worker_lanes.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/workflow.rs
// └── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
use super::*;

const POLICY_POKE: &str = "The provider flagged the previous request (cyber_policy). Keep going only with permitted work. Respect the restriction, do not repeat completed actions, and stop if nothing safe remains.";

pub(super) fn reserve_policy_poke(
    agent: &Agent,
    lease: &crate::agent::TurnLease,
    error: &anyhow::Error,
) -> Result<bool> {
    let message = crate::util::format_error_chain(error);
    if !crate::network_retry::is_cyber_policy_error(&message)
        || crate::network_retry::hosted_turn_stop(&message).is_some()
        || lease.was_interrupted(&agent.graceful_shutdown_signal())
        || agent.has_soft_interrupts()
        || agent.last_message_role() != Some(crate::message::Role::User)
    {
        return Ok(false);
    }
    // Native agent loops only receive the last *visible* user prompt. The
    // serverless relay is the exception: it forwards the full native history.
    let provider = agent.provider_handle();
    if provider.owns_agent_loop() && provider.name() != "serverless" {
        return Ok(false);
    }
    initialize_remote_session(
        agent.session_id(),
        crate::config::config().features.auto_poke,
    )?;
    update_state(agent.session_id(), |state| {
        if continuation_suppression(state).is_some() {
            return Ok(false);
        }
        state.turns += 1;
        state.last_notice = Some(POLICY_POKE.into());
        Ok(true)
    })
}

fn provider_denied_action(agent: &Agent) -> bool {
    // A native safety denial can precede successful reads and a normal end_turn.
    agent
        .messages()
        .iter()
        .rev()
        .take_while(|message| !crate::session::is_authentic_user_prompt(message))
        .flat_map(|message| message.content.iter())
        .any(|block| {
            matches!(block,
                crate::message::ContentBlock::ToolResult { is_error: Some(true), content, .. }
                    if content.starts_with("Permission for this action has been denied. Reason: [")
            )
        })
}

fn publish_skip(session_id: &str, event_tx: &mpsc::UnboundedSender<ServerEvent>, notice: String) {
    crate::logging::info(&format!(
        "Remote continuation paused for session {session_id}: {notice}"
    ));
    if let Err(error) = event_tx.send(ServerEvent::Notification {
        from_session: "runtime".into(),
        from_name: Some("cloud continuation".into()),
        notification_type: crate::protocol::NotificationType::Message {
            scope: Some("runtime".into()),
            channel: None,
            tldr: None,
        },
        message: notice,
    }) {
        crate::logging::debug(&format!(
            "Could not broadcast remote continuation pause for {session_id}: {error}"
        ));
    }
}

/// Run inside the server turn task before releasing its processing guard. Never
/// recursively invokes turn_failover, and rereads durable state each turn so
/// stop/status work from another connection while a model/tool is busy.
#[cfg(test)]
pub(in crate::server) async fn run_followups(
    agent: &mut Agent,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let lease = agent.claim_server_turn()?;
    run_reserved_followups(agent, &lease, Ok(()), event_tx).await
}

pub(in crate::server) async fn run_reserved_followups(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    mut result: Result<()>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    agent.validate_server_turn(lease)?;
    // A deliberate empty reply did no work. Deciding a follow-up after it
    // would spend a poke on a turn the policy already judged.
    if agent.last_turn_no_reply() {
        return Ok(());
    }
    let session_id = agent.session_id().to_string();
    // Unrelated failures must not initialize (or be replaced by errors from)
    // the continuation store. An eligible first error initializes it on demand.
    if result.is_ok() {
        initialize_remote_session(&session_id, crate::config::config().features.auto_poke)?;
    }
    // The original message and all its daemon pokes share this budget. Neither
    // a new tool round nor a successful todo poke can reset it mid-dispatch.
    let mut policy_poke_used = false;
    let mut in_followup = false;
    agent.start_auto_poke_tracking(false);
    loop {
        if let Err(error) = result {
            if !policy_poke_used && reserve_policy_poke(agent, lease, &error)? {
                policy_poke_used = true;
                in_followup = true;
                // A reminder-only turn is persisted and broadcast as [auto] system
                // context. Never resubmit the original prompt, attachments or tools.
                result = crate::server::client_lifecycle::process_reserved_message_streaming_mpsc(
                    agent,
                    lease,
                    "",
                    Vec::new(),
                    Some(POLICY_POKE.into()),
                    event_tx.clone(),
                )
                .await;
                continue;
            }
            if in_followup {
                update_state(&session_id, |state| {
                    record_followup_error(state, &error);
                    Ok(())
                })?;
            }
            return Err(error);
        }
        let mut snapshot = snapshot(&session_id)?;
        let pause = if lease.was_interrupted(&agent.graceful_shutdown_signal()) {
            Some("the turn was interrupted.")
        } else if provider_denied_action(agent) {
            Some("the provider denied an action. Review the denial before continuing.")
        } else {
            None
        };
        if let Some(reason) = pause {
            if snapshot
                .todos
                .iter()
                .any(todo::followup::is_incomplete_todo)
            {
                let notice = format!("Auto-poke skipped: {reason}");
                update_state(&session_id, |state| {
                    state.last_notice = Some(notice.clone());
                    Ok(())
                })?;
                publish_skip(&session_id, &event_tx, notice);
            }
            return Ok(());
        }
        // Without jcode's todo tool the model cannot close its seeded lane
        // tasks, so its finished turn closes them before any poke is decided.
        if !agent.provider_handle().offers_todo_tool()
            && let Err(error) = todo::complete_unmirrored_worker_lane(&session_id)
        {
            crate::logging::warn(&format!(
                "Failed to close hidden lane tasks for {session_id}: {error}"
            ));
        }
        snapshot = self::snapshot(&session_id)?;
        // A worker can still be waiting for this turn to release the agent
        // lock before dispatch can assign its lane.
        snapshot.defer_worker_lanes = snapshot
            .todos
            .iter()
            .any(todo::stages::lane_requests_worker)
            && !todo::is_lane_worker(&session_id);
        maybe_flag_sync_wait(agent, &session_id, &snapshot, &event_tx)?;
        snapshot.running_workers = snapshot
            .todos
            .iter()
            .filter_map(|todo| todo.assigned_to.as_ref())
            .filter(|id| {
                id.as_str() != session_id && crate::turn_cancel_registry::has_active_turn(id)
            })
            .cloned()
            .collect();
        // The process-backed task list cannot see durable await_members waits.
        // Keep those verified by the snapshot, replacing only process facts.
        snapshot
            .running_background_tasks
            .retain(|id| id.starts_with(todo::await_dependency::ID_PREFIX));
        snapshot.running_background_tasks.extend(
            crate::background::global()
                .list()
                .await
                .into_iter()
                .filter(|task| {
                    task.session_id == session_id
                        && matches!(task.status, crate::bus::BackgroundTaskStatus::Running)
                })
                .map(|task| task.task_id),
        );
        let current_todo_fp = todo_fingerprint(&session_id);
        let now_secs = now_unix_secs();
        let stalled = agent.auto_poke_stopped();
        let decision = update_state(&session_id, |state| {
            maybe_rearm_paused_state(&session_id, state, now_secs, current_todo_fp.as_deref());
            if stalled && continuation_suppression(state).is_none() {
                state.last_notice = Some(todo::TOOL_FREE_POKE_NOTICE.into());
                return Ok(todo::Decision {
                    notice: state.last_notice.clone(),
                    ..Default::default()
                });
            }
            state
                .policy
                .set_gate_digest_enabled(crate::config::config().features.todo_gate_digest);
            Ok(next_followup(state, &snapshot))
        })?;
        apply_effects(&session_id, &decision.effects)?;
        let Some(followup) = decision.follow_up else {
            if let Some(notice) = decision.notice {
                publish_skip(&session_id, &event_tx, notice);
            }
            return Ok(());
        };
        // Publish continuation as progress, never a terminal event. Every
        // observer sees the same harness decision without dispatching a poke.
        if event_tx
            .send(ServerEvent::Notification {
                from_session: "runtime".into(),
                from_name: Some("daemon continuation".into()),
                notification_type: crate::protocol::NotificationType::Message {
                    scope: Some("runtime".into()),
                    channel: None,
                    tldr: None,
                },
                message: followup.notice.clone(),
            })
            .is_err()
        {
            crate::logging::debug("Continuation observer disconnected");
        }
        crate::logging::info(&format!(
            "AUTO_POKE_DECISION owner=daemon session={session_id} action=continue kind={:?}",
            followup.kind
        ));
        // Completion gate state is committed before dispatch so it survives reloads.
        in_followup = true;
        agent.start_auto_poke_tracking(true);
        let attempt = crate::server::client_lifecycle::process_reserved_message_streaming_mpsc(
            agent,
            lease,
            &followup.message,
            Vec::new(),
            None,
            event_tx.clone(),
        )
        .await;
        result = crate::server::turn_failover::retry_turn_with_server_failover(
            agent,
            lease,
            attempt,
            None,
            event_tx.clone(),
        )
        .await;
    }
}
