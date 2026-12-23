// Purpose: Process client prompts, locked messages and context wakes through retry and continuation.
// Invariants: Preserve lease validation, role and reminder, publish context once and run follow-ups on the same reservation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/interruption.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/progress.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/workflow.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/claude_code.rs
// └── crates/jcode-app-core/src/server/turn_failover/tests/message_turns.rs
use super::*;

/// Run a message turn, and when enabled, transparently fail over to the next
/// pool-approved account and retry the same turn on a usage/rate-limit error.
#[cfg(test)]
pub(in crate::server) async fn process_message_with_server_failover(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    enabled: bool,
) -> anyhow::Result<()> {
    let lease = agent.lock().await.claim_server_turn()?;
    process_reserved_message_with_server_failover(
        agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
        enabled,
        false,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn process_reserved_message_with_server_failover(
    agent: Arc<Mutex<Agent>>,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    enabled: bool,
    reuse_input: bool,
    display_role: Option<crate::session::StoredDisplayRole>,
) -> anyhow::Result<()> {
    let mut guard = agent.lock().await;
    // The claim-time check released the lock; the provider may have changed.
    if images.is_empty() && guard.provider_handle().is_stale_wake(content) {
        guard.end_turn_without_reply();
        return Ok(());
    }
    if reuse_input {
        let result = guard
            .continue_turn_after_failover(lease, system_reminder, event_tx.clone())
            .await;
        return crate::server::runtime_ssh_loops::run_reserved_followups(
            &mut guard, lease, result, event_tx,
        )
        .await;
    }
    let reminder = system_reminder.clone();
    if display_role.is_none()
        && !crate::todo::is_auto_poke_message(content)
        // A forwarded wake is Claude Code's own follow-up, not a user turn.
        && !jcode_message_types::is_provider_wake(content)
        && let Err(error) = crate::server::runtime_ssh_loops::rearm_on_user_turn(guard.session_id())
    {
        crate::logging::warn(&format!("Could not rearm SSH loop on user turn: {error}"));
    }
    let result = crate::server::client_lifecycle::process_reserved_message_with_role(
        &mut guard,
        lease,
        content,
        images,
        system_reminder,
        event_tx.clone(),
        display_role,
    )
    .await;
    let result = if enabled {
        retry_turn_with_server_failover(&mut guard, lease, result, reminder, event_tx.clone()).await
    } else {
        result
    };
    crate::server::runtime_ssh_loops::run_reserved_followups(&mut guard, lease, result, event_tx)
        .await
}

/// Server-initiated turn (swarm spawn/assign, wake, headless reload recovery)
/// on an already locked agent. No client runs a countdown for these turns, so
/// the server always applies the account router itself.
#[cfg(test)]
pub(in crate::server) async fn process_locked_message_with_server_failover(
    agent: &mut Agent,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    let lease = agent.claim_server_turn()?;
    process_reserved_locked_message_with_server_failover(
        agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}

pub(in crate::server) async fn process_reserved_locked_message_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    let reminder = system_reminder.clone();
    let result = crate::server::client_lifecycle::process_reserved_message_streaming_mpsc(
        agent,
        lease,
        content,
        images,
        system_reminder,
        event_tx.clone(),
    )
    .await;
    let result =
        retry_turn_with_server_failover(agent, lease, result, reminder, event_tx.clone()).await;
    crate::server::runtime_ssh_loops::run_reserved_followups(agent, lease, result, event_tx).await
}

/// A server wake has no local user echo. Persist it as a context entry and
/// publish its delivery before streaming, including when receipt notifications
/// were disabled. Failover retries reuse that entry rather than publishing it
/// again.
pub(in crate::server) async fn process_reserved_locked_context_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    system_reminder: Option<String>,
    display_role: crate::session::StoredDisplayRole,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    let reminder = system_reminder.clone();
    let result = agent
        .run_reserved_streaming_mpsc(
            lease,
            content,
            Vec::new(),
            system_reminder,
            event_tx.clone(),
            Some(display_role),
        )
        .await;
    if result.is_ok() {
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "turn_completed",
                "message_turn_finished",
            )
            .with_session_id(agent.session_id().to_string())
            .force_attribution(),
        );
        crate::process_memory::release_retained_heap_debounced(
            "server_turn_completed",
            std::time::Duration::from_secs(30),
        );
    }
    let result =
        retry_turn_with_server_failover(agent, lease, result, reminder, event_tx.clone()).await;
    crate::server::runtime_ssh_loops::run_reserved_followups(agent, lease, result, event_tx).await
}

/// [`process_locked_message_with_server_failover`] for callers holding an
/// `Arc<Mutex<Agent>>`.
#[cfg(test)]
pub(in crate::server) async fn process_server_initiated_message(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    let mut guard = agent.lock().await;
    process_locked_message_with_server_failover(
        &mut guard,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}
