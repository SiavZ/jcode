// Purpose: Append context, queue or clear interrupts, send account notices and background the running tool.
// Invariants: Keep interrupt IDs and source attribution and report whether the current tool accepted the signal.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_turn_controls.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/running_tool_registry.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/request_watchdog.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_turn_controls.rs
// └── crates/jcode-app-core/src/server/client_processing.rs
use super::*;

pub(in crate::server::client_lifecycle) async fn append_context_message(
    id: u64,
    content: &str,
    images: Vec<(String, String)>,
    client_session_id: &str,
    client_is_processing: bool,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let Ok(mut agent) = agent.try_lock() else {
        send_agent_busy_error(
            id,
            "context_message",
            client_session_id,
            client_is_processing,
            client_event_tx,
        );
        return;
    };
    let result = agent.append_user_context_message(content, images);
    let event = match result {
        Ok(()) => ServerEvent::ContextMessageAdded { id },
        Err(error) => ServerEvent::Error {
            id,
            message: crate::util::format_error_chain(&error),
            retry_after_secs: None,
            server_resumes: false,
        },
    };
    if let Err(error) = client_event_tx.send(event) {
        crate::logging::debug(&format!(
            "Client disconnected before event delivery: {error}"
        ));
    }
}

pub(in crate::server::client_lifecycle) async fn try_available_models_snapshot(
    agent: &Arc<Mutex<Agent>>,
) -> Option<Arc<str>> {
    Some(Arc::clone(
        &try_available_models_catalog_offloaded(agent)
            .await?
            .dedup_key,
    ))
}

/// Tell the client about account pins restore had to drop for the session it
/// now drives. A busy agent keeps them; its next turn announces them.
pub(in crate::server::client_lifecycle) fn send_pending_account_notices(
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Ok(mut agent_guard) = agent.try_lock() {
        for notice in agent_guard.take_account_notices() {
            if client_event_tx.send(notice).is_err() {
                crate::logging::debug("Client disconnected before account notice publication");
            }
        }
    }
}

/// A Claude Code wake forwarded while a turn waits for a usage-limit reset,
/// or while a user message replaces that retry, joins the queue: as a prompt
/// it would cancel the retry or take the turn from that message.
pub(in crate::server::client_lifecycle) fn queue_wake_for_parked_turn(
    control: &SessionControlHandle,
    content: &str,
) -> bool {
    jcode_message_types::is_provider_wake(content)
        && (crate::server::usage_limit_resume::has_pending_resume(&control.session_id)
            || crate::server::usage_limit_resume::replacement_pending(&control.session_id))
        && control.queue_soft_interrupt(
            content.to_string(),
            Vec::new(),
            false,
            SoftInterruptSource::BackgroundTask,
        )
}

#[allow(clippy::too_many_arguments)]
pub(in crate::server::client_lifecycle) fn queue_soft_interrupt(
    id: u64,
    content: String,
    images: Vec<(String, String)>,
    urgent: bool,
    jarvis_voice: bool,
    client_id: Option<String>,
    session_control: &SessionControlHandle,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let source = if jarvis_voice {
        SoftInterruptSource::JarvisUser
    } else {
        SoftInterruptSource::User
    };
    let content_bytes = content.len();
    let content_chars = content.chars().count();
    crate::logging::info(&format!(
        "SERVER_SOFT_INTERRUPT_QUEUE_REQUEST id={} session={} source={:?} urgent={} content_bytes={} content_chars={} client_id={}",
        id,
        session_control.session_id,
        source,
        urgent,
        content_bytes,
        content_chars,
        client_id.is_some()
    ));
    let queued =
        session_control.queue_soft_interrupt_with_id(content, images, urgent, source, client_id);
    let response = if queued {
        ServerEvent::Ack { id }
    } else {
        ServerEvent::Error {
            id,
            message: "Soft interrupt queue is unavailable".into(),
            retry_after_secs: None,
            server_resumes: false,
        }
    };
    let response_queued = client_event_tx.send(response).is_ok();
    crate::logging::info(&format!(
        "SERVER_SOFT_INTERRUPT_QUEUE_RESULT id={} session={} queued={} response_queued={}",
        id, session_control.session_id, queued, response_queued
    ));
}

pub(in crate::server::client_lifecycle) fn cancel_soft_interrupts_by_id(
    id: u64,
    session_id: &str,
    client_ids: &[String],
    session_control: &SessionControlHandle,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let event = match session_control.cancel_soft_interrupts_by_id(client_ids) {
        Ok((cancelled, not_queued)) => ServerEvent::SoftInterruptsCancelled {
            id,
            cancelled,
            not_queued,
        },
        Err(error) => ServerEvent::Error {
            id,
            message: format!("Could not cancel soft interrupts for {session_id}: {error}"),
            retry_after_secs: None,
            server_resumes: false,
        },
    };
    if client_event_tx.send(event).is_err() {
        crate::logging::debug("Soft interrupt control response receiver closed");
    }
}

pub(in crate::server::client_lifecycle) fn clear_soft_interrupts(
    id: u64,
    session_id: &str,
    session_control: &SessionControlHandle,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    crate::logging::info(&format!(
        "SERVER_SOFT_INTERRUPT_CLEAR_REQUEST id={} session={} control_session={}",
        id, session_id, session_control.session_id
    ));
    let event = match session_control.clear_soft_interrupts() {
        Ok(()) => ServerEvent::Ack { id },
        Err(error) => ServerEvent::Error {
            id,
            message: format!("Could not clear soft interrupts for {session_id}: {error}"),
            retry_after_secs: None,
            server_resumes: false,
        },
    };
    if client_event_tx.send(event).is_err() {
        crate::logging::debug("Soft interrupt control response receiver closed");
    }
}

pub(in crate::server::client_lifecycle) fn move_tool_to_background(
    id: u64,
    session_control: &SessionControlHandle,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    crate::logging::info(&format!(
        "SERVER_BACKGROUND_TOOL_REQUEST id={} session={}",
        id, session_control.session_id
    ));
    let running = crate::running_tool_registry::current(&session_control.session_id);
    // Fire regardless: the agent resets the signal before every tool wait, so
    // an idle fire is harmless, and this keeps the pre-#1778 behavior.
    let signalled = session_control.request_background_current_tool();
    let ack_queued = client_event_tx.send(ServerEvent::Ack { id }).is_ok();
    let running = running.filter(|_| signalled);
    let moved = running.is_some();
    let (tool_call_id, tool_name) = match running {
        Some(tool) => (Some(tool.call_id), Some(tool.name)),
        None => (None, None),
    };
    if client_event_tx
        .send(ServerEvent::BackgroundToolResult {
            id,
            moved,
            tool_call_id,
            tool_name,
        })
        .is_err()
    {
        crate::logging::debug("Client disconnected before event delivery");
    }
    crate::logging::info(&format!(
        "SERVER_BACKGROUND_TOOL_RESULT id={} session={} signalled={} ack_queued={}",
        id, session_control.session_id, signalled, ack_queued
    ));
}
