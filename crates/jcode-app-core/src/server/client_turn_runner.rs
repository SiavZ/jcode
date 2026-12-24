// Purpose: Run a reserved turn with failover, account retry tracking, status publication and mobile updates.
// Invariants: Capture failure state before terminal publication and finish event delivery before releasing the turn lease.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/server/client_account_retry.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_runtime_types.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_turn_runner.rs
// └── crates/jcode-app-core/src/server/client_processing.rs
use super::*;
use crate::server::session_manager::FailureCategory;
/// The accepted turn's identity, and true when an already echoed input was
/// reused on a new route.
pub(in crate::server::client_lifecycle) type AcceptedTurn = (crate::protocol::TurnIdentity, bool);

#[allow(clippy::too_many_arguments)]
pub(super) async fn launch(
    sessions: std::sync::Weak<crate::server::SessionManager>,
    attempt: Option<account_retry::Attempt>,
    message: ProcessingMessage,
    client_session_id: &str,
    state: &mut ProcessingState<'_>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    processing_done_tx: &mpsc::UnboundedSender<ProcessingCompletion>,
    client_terminal_env: Vec<(String, String)>,
    swarm: &SwarmStatusRefs<'_>,
    turn_lease: crate::agent::TurnLease,
) -> Option<AcceptedTurn> {
    let reuse = attempt.as_ref().is_some_and(|a| a.reuse);
    let ProcessingMessage {
        inline_html,
        jarvis_voice,
        id,
        content,
        images,
        system_reminder,
        active_skill: _,
        server_failover,
        typed: _,
    } = message;
    let publication = crate::server::swarm::begin_turn_publication(client_session_id).await;
    publication
        .publish_start(update_member_status(
            client_session_id,
            "running",
            Some(truncate_detail(&content, 120)),
            swarm.members,
            swarm.swarms_by_id,
            Some(swarm.event_history),
            Some(swarm.event_counter),
            Some(swarm.event_tx),
        ))
        .await;

    let owned_worker = swarm
        .members
        .read()
        .await
        .get(client_session_id)
        .is_some_and(|member| member.report_back_to_session_id.is_some());
    if owned_worker {
        crate::agents_status::mark_worker(client_session_id);
    } else {
        crate::agents_status::load_plan_from_disk(client_session_id);
    }
    let (start_message_index, pending_queue, signal) = {
        let mut agent_guard = agent.lock().await;
        if owned_worker {
            agent_guard.set_inline_output_tap(true);
        }
        (
            agent_guard.message_count(),
            agent_guard.soft_interrupt_queue(),
            agent_guard.graceful_shutdown_signal(),
        )
    };
    let agent = Arc::clone(agent);
    let report_agent = Arc::clone(&agent);
    let events = crate::server::state::TurnEventChannel::new(
        client_session_id.to_string(),
        Arc::clone(swarm.members),
        client_event_tx.clone(),
        &turn_lease,
    );
    let tx = events.sender();
    let done_tx = processing_done_tx.clone();
    let completion_session_id = client_session_id.to_string();
    let completion_swarm = crate::server::live_turn::LiveTurnSwarmContext::new(
        swarm.members,
        swarm.swarms_by_id,
        swarm.event_history,
        swarm.event_counter,
        swarm.event_tx,
    );
    let push_session_id = client_session_id.to_string();
    let accepted = turn_lease.identity().clone();
    crate::mobile_push::clear_cancelled(&push_session_id);
    let turn_started = Instant::now();
    crate::logging::info(&format!("Processing message id={} spawning task", id));
    *state.task = crate::runtime_activity::spawn_session(client_session_id, async move {
        let event_tx = tx.clone();
        let mut stop_reason = crate::protocol::TurnStopReason::Failure;
        let result = match std::panic::AssertUnwindSafe(crate::hooks::with_client_terminal_env(
            client_terminal_env,
            async {
                publication
                    .run(
                        signal,
                        crate::tool::inline_html::ISSUER.scope(
                            inline_html.then(|| push_session_id.clone()),
                            crate::server::turn_failover::process_reserved_message_with_server_failover(
                                agent,
                                &turn_lease,
                                &content,
                                images,
                                system_reminder,
                                event_tx,
                                server_failover,
                                reuse,
                                jarvis_voice
                                    .then_some(crate::session::StoredDisplayRole::JarvisUser),
                            ),
                        ),
                    )
                    .await
                    .unwrap_or(Ok(()))
            },
        ))
        .catch_unwind()
        .await
        {
            Ok(result) => result,
            Err(panic_payload) => {
                stop_reason = crate::protocol::TurnStopReason::Crash;
                let msg = if let Some(text) = panic_payload.downcast_ref::<&str>() {
                    text.to_string()
                } else if let Some(text) = panic_payload.downcast_ref::<String>() {
                    text.clone()
                } else {
                    "unknown panic".to_string()
                };
                crate::logging::error(&format!(
                    "Processing task PANICKED for message id={}: {}",
                    id, msg
                ));
                Err(anyhow::anyhow!("Processing task panicked: {}", msg))
            }
        };
        match &result {
            Ok(()) => crate::logging::info(&format!(
                "Processing task completed OK for message id={}",
                id
            )),
            Err(error) => crate::logging::warn(&format!(
                "Processing task completed with error for message id={}: {}",
                id, error
            )),
        }
        if tx
            .send(ServerEvent::StatusDetail {
                detail: crate::protocol::turn_step_detail("waiting for agent to release session"),
            })
            .is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        let failure = result
            .as_ref()
            .err()
            .filter(|_| !server_reload_starting())
            .and_then(|error| FailureCategory::classify(stop_reason, error));
        let mut retry_ready = false;
        let (completion_report, push_body, push_title, push_dir, push_prompt, quiet) = {
            let agent = report_agent.lock().await;
            // A deliberate empty reply, or a wake dropped before it ran, did
            // no work: settle without a report, as daemon-owned turns do.
            let quiet = result.is_ok() && agent.last_turn_no_reply();
            // EOF can discard the actor's completion queue. Capture the final
            // result here, before publishing the terminal, while this producer
            // still owns both the lease and the exact transcript tail.
            if let Some(category) = failure
                && (reuse || agent.message_count() > start_message_index)
                && let Some(sessions) = sessions.upgrade()
            {
                sessions.record_turn_failure(&push_session_id, &agent, &turn_lease, category);
            }
            if let (Some(attempt), Err(error)) = (attempt, &result) {
                retry_ready = attempt.failed(
                    &agent,
                    start_message_index,
                    &crate::util::format_error_chain(error),
                );
            }
            let session = agent.session_for_split();
            let plan = crate::agents_status::plan_title(&push_session_id);
            let title = crate::mobile_sync::synced_session_title(session, plan.as_deref())
                .unwrap_or_else(|| session.display_name());
            let messages = session.messages.get(start_message_index..).unwrap_or(&[]);
            (
                agent.recent_assistant_output_tail_after(start_message_index),
                agent
                    .final_assistant_text_after(start_message_index)
                    .unwrap_or_else(String::new),
                title.to_owned(),
                agent.working_dir().map(str::to_string),
                crate::mobile_push::turn_prompt(messages, &content),
                quiet,
            )
        };
        crate::agents_status::turn_finished(
            &push_session_id,
            result
                .as_ref()
                .err()
                .map(crate::util::format_error_chain)
                .as_deref(),
        );
        // Mobile push: fire-and-forget, skipped for user cancellation and for
        // swarm worker sessions (their coordinator reports instead).
        if !owned_worker && !crate::mobile_push::take_cancelled(&push_session_id) {
            let turn = crate::mobile_push::TurnDetails {
                elapsed: turn_started.elapsed(),
                prompt: push_prompt,
            };
            match &result {
                Ok(()) if quiet => {}
                Ok(())
                    if crate::mobile_push::should_push_turn_done(
                        &push_session_id,
                        turn.elapsed,
                    ) =>
                {
                    crate::mobile_push::notify_turn(
                        crate::mobile_push::PushKind::TurnDone,
                        &push_session_id,
                        Some(&push_title),
                        &push_body,
                        Some(id),
                        push_dir.as_deref(),
                        Some(turn),
                    );
                }
                Ok(()) => crate::mobile_push::note_skipped(
                    crate::mobile_push::PushKind::TurnDone,
                    &format!(
                        "turn too short ({}s) for a non-iOS session",
                        turn.elapsed.as_secs()
                    ),
                ),
                Err(error) => crate::mobile_push::notify_turn(
                    crate::mobile_push::PushKind::TurnError,
                    &push_session_id,
                    Some(&push_title),
                    &crate::util::format_error_chain(error),
                    Some(id),
                    push_dir.as_deref(),
                    Some(turn),
                ),
            }
        }
        // The initial History can omit detailed routes. A fast gateway rejection
        // can beat GetModelCatalog, leaving no named account to switch to. Put
        // the local snapshot ahead of that error on the same ordered channel.
        // Never hold the agent lock or delay an error on a slow catalog build.
        if retry_ready
            && let Ok(Some(catalog)) = tokio::time::timeout(
                Duration::from_millis(250),
                try_available_models_catalog_offloaded(&report_agent),
            )
            .await
            && let Some(event) = catalog.live_event()
            && tx.send(event.clone()).is_err()
        {
            crate::logging::debug("Client disconnected before account retry catalog delivery");
        }
        let pending = pending_queue.lock().map(|queue| queue.len()).unwrap_or(0);
        if pending > 0
            && tx
                .send(ServerEvent::SoftInterruptQueue { pending })
                .is_err()
        {
            crate::logging::debug("Client disconnected before queue status publication");
        }
        crate::server::reload_recovery::recovery_turns::ended(
            &completion_session_id,
            turn_lease.identity(),
            result.is_ok(),
        );
        complete_client_turn(
            id,
            &completion_session_id,
            &publication,
            &result,
            completion_report.clone(),
            stop_reason,
            quiet,
            &tx,
            &completion_swarm,
        )
        .await;
        if done_tx
            .send((
                id,
                result,
                completion_report,
                tokio::task::id(),
                Some(turn_lease.publication_pin()),
                true,
            ))
            .is_err()
        {
            crate::logging::debug("Client disconnected before event delivery");
        }
        events.finish().await;
        let turn_released = turn_lease.released();
        drop(turn_lease);
        crate::server::live_turn::spawn_stranded_background_completions_after_release(
            turn_released,
            completion_session_id,
            report_agent,
            completion_swarm,
        );
    });
    Some((accepted, reuse))
}
