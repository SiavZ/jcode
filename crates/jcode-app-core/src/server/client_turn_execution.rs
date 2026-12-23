// Purpose: Read cancellation-safe request lines and execute streaming turns under a server lease.
// Invariants: Retain partial frame bytes across cancellation and validate the lease before entering the agent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_request_line_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// └── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
//! Execute client turns under their existing reservation and retain cancel-safe request framing.
use super::*;
/// One request line. Unlike `read_line`, this survives losing a `select!`:
/// the bytes of a long line read so far stay in `frame` for the next call.
pub(super) async fn read_request_line(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
    frame: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    if reader.read_until(b'\n', frame).await? == 0 {
        return Ok(None);
    }
    String::from_utf8(std::mem::take(frame))
        .map(Some)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

/// Process a message and stream events (mpsc channel - per-client)
#[cfg(test)]
pub(in crate::server) async fn process_message_streaming_mpsc(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: tokio::sync::mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let mut agent = agent.lock().await;
    let lease = agent.claim_server_turn()?;
    process_reserved_message_streaming_mpsc(
        &mut agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}

/// Execute only with this runtime's non-cloneable turn reservation.
pub(in crate::server) async fn process_reserved_message_streaming_mpsc(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    process_reserved_message_with_role(
        agent,
        lease,
        content,
        images,
        system_reminder,
        event_tx,
        None,
    )
    .await
}

pub(in crate::server) async fn process_reserved_message_with_role(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    display_role: Option<crate::session::StoredDisplayRole>,
) -> Result<()> {
    agent.validate_server_turn(lease)?;
    let session_id = agent.session_id().to_string();
    let result = agent
        .run_reserved_streaming_mpsc(
            lease,
            content,
            images,
            system_reminder,
            event_tx,
            display_role,
        )
        .await;
    if result.is_ok() {
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "turn_completed",
                "message_turn_finished",
            )
            .with_session_id(session_id)
            .force_attribution(),
        );
        crate::process_memory::release_retained_heap_debounced(
            "server_turn_completed",
            std::time::Duration::from_secs(30),
        );
    }
    result
}
