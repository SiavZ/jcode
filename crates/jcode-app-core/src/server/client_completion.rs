// Purpose: Reconcile queued task completions and publish terminal results to the swarm and client.
// Invariants: Check both request and owner task IDs and join finished producers before accepting another turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// └── crates/jcode-app-core/src/server/client_turn_runner.rs
use super::*;

/// Retire finished turns before interpreting a request against client-local state.
/// The task publishes completion before its terminal event, and never waits on
/// this actor. Joining it also closes the cross-thread gap between those sends:
/// a new turn cannot start before the old terminal is on the ordered stream.
pub(in crate::server::client_lifecycle) async fn reconcile_processing_completions(
    mut completion: Option<ProcessingCompletion>,
    receiver: &mut mpsc::UnboundedReceiver<ProcessingCompletion>,
    state: &mut ProcessingState<'_>,
    connection_id: &str,
    connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm: &SwarmStatusRefs<'_>,
) {
    while let Some((done_id, result, completion_report, owner, _finalization, published)) =
        completion.take().or_else(|| match receiver.try_recv() {
            Ok(completion) => Some(completion),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                crate::logging::debug("Processing completion channel disconnected");
                None
            }
        })
    {
        if Some(done_id) != *state.message_id
            || state.task.as_ref().map(|task| task.id()) != Some(owner)
        {
            crate::logging::warn(&format!(
                "Done event id={} doesn't match processing_message_id={:?}, dropping",
                done_id, state.message_id
            ));
            continue;
        }
        if let Some(task) = state.task.take()
            && let Err(error) = task.await
        {
            crate::logging::warn(&format!("Completed turn task failed: {error}"));
        }
        crate::logging::info(&format!(
            "Processing done for message id={}, result={}",
            done_id,
            if result.is_ok() { "ok" } else { "err" }
        ));
        *state.message_id = None;
        *state.client_is_processing = false;
        {
            let mut connections = connections.write().await;
            if let Some(info) = connections.get_mut(connection_id) {
                info.is_processing = false;
                info.current_tool_name = None;
            }
        }
        let done_session = state.session_id.take();
        if !published {
            record_processing_completion(
                done_session.as_deref(),
                &result,
                completion_report,
                swarm,
            )
            .await;
        }
    }
}

pub(in crate::server::client_lifecycle) async fn record_processing_completion(
    done_session: Option<&str>,
    result: &Result<()>,
    completion_report: Option<String>,
    swarm: &SwarmStatusRefs<'_>,
) {
    match result {
        Ok(()) => {
            if let Some(session_id) = done_session {
                update_member_status_with_report(
                    session_id,
                    "ready",
                    None,
                    completion_report,
                    swarm.members,
                    swarm.swarms_by_id,
                    Some(swarm.event_history),
                    Some(swarm.event_counter),
                    Some(swarm.event_tx),
                )
                .await;
            }
        }
        Err(e) => {
            if let Some(session_id) = done_session {
                update_member_status_with_report(
                    session_id,
                    "failed",
                    Some(truncate_detail(&e.to_string(), 120)),
                    completion_report,
                    swarm.members,
                    swarm.swarms_by_id,
                    Some(swarm.event_history),
                    Some(swarm.event_counter),
                    Some(swarm.event_tx),
                )
                .await;
            }
            let retry_after_secs = crate::server::usage_limit_resume::error_retry_after_secs(e);
            if retry_after_secs.is_some() {
                crate::telemetry::record_error(crate::telemetry::ErrorCategory::RateLimited);
            } else {
                let msg = e.to_string();
                let lower = msg.to_lowercase();
                if lower.contains("timeout") {
                    crate::telemetry::record_error(
                        crate::telemetry::ErrorCategory::ProviderTimeout,
                    );
                } else if crate::provider::error_looks_like_credential_failure(&msg)
                    || (lower.contains("403 forbidden")
                        && !jcode_provider_core::failover::is_content_policy_error(&msg))
                {
                    // Use the shared credential-failure classifier instead of a
                    // bare `contains("auth")`: that substring also matched
                    // unrelated errors (e.g. any message mentioning "author" or
                    // OAuth flow noise) and inflated the auth_failed telemetry
                    // counter.
                    crate::telemetry::record_error(crate::telemetry::ErrorCategory::AuthFailed);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn complete_client_turn(
    id: u64,
    session_id: &str,
    publication: &crate::server::swarm::TurnPublication,
    result: &Result<()>,
    completion_report: Option<String>,
    stop_reason: crate::protocol::TurnStopReason,
    quiet: bool,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &crate::server::live_turn::LiveTurnSwarmContext,
) {
    publication
        .complete(async {
            // Keep the terminal event on the same ordered fanout channel as the
            // stream. Sending it later from the owning client's event loop could
            // race ahead of the final MessageEnd for newly attached clients.
            if let Err(error) = &result
                && tx
                    .send(ServerEvent::TurnStopped {
                        reason: stop_reason,
                        message: crate::util::format_error_chain(error),
                        provider_stop_reason: None,
                    })
                    .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            let terminal_event = match &result {
                Ok(()) => ServerEvent::Done { id },
                Err(error) => ServerEvent::Error {
                    id,
                    message: crate::util::format_error_chain(error),
                    // A usage limit carries its reset so the client holds the
                    // turn and resends at the reset.
                    retry_after_secs: crate::server::usage_limit_resume::error_retry_after_secs(
                        error,
                    ),
                    server_resumes: false,
                },
            };
            if quiet {
                crate::server::swarm::settle_quiet_member_turn(
                    session_id,
                    &swarm.members,
                    &swarm.swarms_by_id,
                    Some(&swarm.event_history),
                    Some(&swarm.event_counter),
                    Some(&swarm.event_tx),
                )
                .await;
            } else {
                record_processing_completion(
                    Some(session_id),
                    result,
                    completion_report,
                    &SwarmStatusRefs {
                        members: &swarm.members,
                        swarms_by_id: &swarm.swarms_by_id,
                        event_history: &swarm.event_history,
                        event_counter: &swarm.event_counter,
                        event_tx: &swarm.event_tx,
                    },
                )
                .await;
            }
            if tx.send(terminal_event).is_err() {
                crate::logging::debug("Client disconnected before event delivery");
            }
        })
        .await;
}
