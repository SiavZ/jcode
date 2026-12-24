// Purpose: Refresh session control handles, translate compaction events and route interactive prompts.
// Invariants: Check the reload marker owner and bind prompt responses to the active attachment.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_input_forwarding_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_input_forwarding_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/control_requests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// └── crates/jcode-app-core/src/server/client_turn_runner.rs
//! Client event deduplication, compaction, and session control handles.

use super::*;

/// Session and payload of a todo snapshot, for skipping identical resends.
pub(super) fn todos_event_key(event: &ServerEvent) -> Option<(String, String)> {
    match event {
        ServerEvent::Todos {
            session_id,
            payload,
            ..
        } => Some((session_id.clone(), payload.clone())),
        _ => None,
    }
}

pub(super) fn server_reload_starting() -> bool {
    // Serverless sockets share a runtime directory. Only the draining server
    // will disconnect its clients after sending Reloading.
    matches!(
        crate::server::recent_reload_state(RELOAD_STARTING_GUARD_MAX_AGE),
        Some(state) if state.pid == std::process::id()
            && state.phase == crate::server::ReloadPhase::Starting
    )
}

pub(super) fn compaction_server_event(event: crate::compaction::CompactionEvent) -> ServerEvent {
    ServerEvent::Compaction {
        trigger: event.trigger,
        pre_tokens: event.pre_tokens,
        post_tokens: event.post_tokens,
        tokens_saved: event.tokens_saved,
        duration_ms: event.duration_ms,
        messages_dropped: event.messages_dropped,
        messages_compacted: event.messages_compacted,
        summary_chars: event.summary_chars,
        active_messages: event.active_messages,
    }
}

pub(super) async fn poll_agent_compaction_completion(
    agent: Arc<Mutex<Agent>>,
) -> Option<ServerEvent> {
    let mut agent_guard = agent.lock().await;
    agent_guard
        .poll_compaction_completion_event()
        .map(compaction_server_event)
}

pub(super) async fn refresh_session_control_handle(
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    shutdown_signals: &Arc<RwLock<HashMap<String, InterruptSignal>>>,
    soft_interrupt_queues: &SessionInterruptQueues,
) -> SessionControlHandle {
    let started = Instant::now();
    let agent_guard = match agent.try_lock() {
        Ok(agent_guard) => agent_guard,
        Err(_) => {
            crate::logging::warn(&format!(
                "refresh_session_control_handle: waiting for busy agent lock for session {}; cancel/control requests on this connection may be delayed",
                session_id
            ));
            let fallback_stop_signal = shutdown_signals.read().await.get(session_id).cloned();
            let fallback_soft_interrupt_queue =
                soft_interrupt_queues.read().await.get(session_id).cloned();
            if let Some(soft_interrupt_queue) = fallback_soft_interrupt_queue {
                // A missing shutdown-signal registration (e.g. a session created
                // through the headless spawn path) must not force this connection
                // to block on the busy agent mutex: cancels fired through the
                // handle fan out to the running turn's own signal via the
                // turn-cancel registry (issue #428), so a detached signal is a
                // safe stand-in.
                let stop_signal = fallback_stop_signal.unwrap_or_else(|| {
                    crate::logging::warn(&format!(
                        "refresh_session_control_handle: no registered shutdown signal for busy session {}; using detached signal (cancels reach the running turn via the turn cancel registry)",
                        session_id
                    ));
                    InterruptSignal::new()
                });
                crate::logging::warn(&format!(
                    "refresh_session_control_handle: using lock-free cancel-only control handle for busy session {} after {}ms",
                    session_id,
                    started.elapsed().as_millis()
                ));
                return SessionControlHandle::cancel_only(
                    session_id,
                    soft_interrupt_queue,
                    stop_signal,
                );
            }
            let agent_guard = agent.lock().await;
            crate::logging::warn(&format!(
                "refresh_session_control_handle: acquired agent lock for session {} after {}ms",
                session_id,
                started.elapsed().as_millis()
            ));
            agent_guard
        }
    };
    SessionControlHandle::new(
        session_id,
        agent_guard.soft_interrupt_queue(),
        agent_guard.background_tool_signal(),
        agent_guard.graceful_shutdown_signal(),
    )
    .with_provider(agent_guard.provider_handle())
}

/// End `forward_client_input`, and answer "no" to every approval and access
/// check its client left open or never saw.
pub(super) async fn stop_client_input(
    forwarder: &mut tokio::task::JoinHandle<()>,
    tool_approvals: &Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<bool>>>>,
) {
    forwarder.abort();
    if let Err(error) = forwarder.await
        && !error.is_cancelled()
    {
        crate::logging::warn(&format!("Client stdin forwarder failed: {error}"));
    }
    tool_approvals.lock().await.clear();
}

/// Forward prompts only to their owning attachment and retain response senders.
pub(super) async fn forward_client_input(
    mut requests: mpsc::UnboundedReceiver<crate::tool::ClientInputRequest>,
    client_event_tx: mpsc::UnboundedSender<ServerEvent>,
    stdin_responses: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>>,
    ask_user_responses: AskUserResponses,
    supports_ask_user: Arc<AtomicBool>,
    tool_approvals: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<bool>>>>>,
) {
    while let Some(req) = requests.recv().await {
        let event = match req {
            crate::tool::ClientInputRequest::Stdin(req) => {
                stdin_responses
                    .lock()
                    .await
                    .insert(req.request_id.clone(), req.response_tx);
                ServerEvent::StdinRequest {
                    request_id: req.request_id,
                    prompt: req.prompt,
                    is_password: req.is_password,
                    tool_call_id: String::new(),
                }
            }
            crate::tool::ClientInputRequest::AskUser(req) => {
                // Disconnect clears the flag, then the map, under this lock.
                let mut responses = ask_user_responses.lock().await;
                if !supports_ask_user.load(std::sync::atomic::Ordering::Relaxed) {
                    continue;
                }
                responses.insert(req.request_id.clone(), req.response_tx);
                drop(responses);
                ServerEvent::AskUser {
                    request_id: req.request_id,
                    tool_call_id: req.tool_call_id,
                    questions: req.questions,
                }
            }
            crate::tool::ClientInputRequest::ToolApproval(req) => {
                tool_approvals
                    .lock()
                    .await
                    .insert(req.request_id.clone(), req.response_tx);
                ServerEvent::ToolApproval {
                    request_id: req.request_id,
                    tool_call_id: req.tool_call_id,
                    tool_name: req.tool_name,
                    input: req.input,
                }
            }
            crate::tool::ClientInputRequest::FullAccessCheck {
                request_id,
                response_tx,
            } => {
                tool_approvals
                    .lock()
                    .await
                    .insert(request_id.clone(), response_tx);
                ServerEvent::FullAccessCheck { request_id }
            }
            crate::tool::ClientInputRequest::AskUserClosed(request_id) => {
                if ask_user_responses
                    .lock()
                    .await
                    .remove(&request_id)
                    .is_none()
                {
                    continue;
                }
                ServerEvent::AskUserClosed {
                    request_id,
                    error: None,
                }
            }
        };
        if let Err(error) = client_event_tx.send(event) {
            // No attachment can answer. Drop its sender now instead of leaving
            // the tool waiting until timeout or a later disconnect cleanup.
            // Closed first: a refused approval looks at it (`lost`).
            requests.close();
            match error.0 {
                ServerEvent::StdinRequest { request_id, .. } => {
                    stdin_responses.lock().await.remove(&request_id);
                }
                ServerEvent::AskUser { request_id, .. } => {
                    ask_user_responses.lock().await.remove(&request_id);
                }
                ServerEvent::ToolApproval { request_id, .. }
                | ServerEvent::FullAccessCheck { request_id } => {
                    tool_approvals.lock().await.remove(&request_id);
                }
                _ => {}
            }
            crate::logging::debug("Client input attachment closed; forwarding stopped");
            break;
        }
    }
}

#[cfg(test)]
#[path = "client_input_forwarding_tests.rs"]
mod forwarding_tests;
