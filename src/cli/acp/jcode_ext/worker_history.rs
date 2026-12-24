// Purpose: Load the transcript of a swarm worker and replay it read-only.
// Invariants: A worker is never attached, so its approvals stay with its own client.
// Outbound module/file tree:
// src/cli/acp/jcode_ext/worker_history.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/acp/control.rs
// └── src/cli/acp/jcode_ext.rs
use super::*;

/// A worker's transcript, read live through the daemon as the worker itself
/// (`comm_read_context`, which only reads; its spawner is not necessarily a
/// coordinator that may read it). A worker still in its turn is busy, so the
/// read is retried until the turn ends. When the daemon cannot serve it (the
/// worker is gone), the session store has the transcript.
async fn worker_history(child: &str) -> Result<Vec<crate::protocol::HistoryMessage>> {
    let request = Request::CommReadContext {
        id: 1,
        session_id: child.into(),
        target_session: child.into(),
    };
    let deadline = tokio::time::Instant::now() + control::CONTROL_TIMEOUT;
    let live = loop {
        let reply = one_shot_request(&request, |event| match event {
            ServerEvent::CommContextHistory { messages, .. } => Some(Ok(Ok(messages))),
            ServerEvent::Error {
                message,
                retry_after_secs,
                ..
            } => Some(Ok(Err((message, retry_after_secs)))),
            _ => None,
        })
        .await;
        match reply {
            Ok(Err((_, Some(wait)))) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_secs(wait.max(1))).await;
            }
            Ok(Err((message, _))) => break Err(anyhow::anyhow!(message)),
            Ok(Ok(messages)) => break Ok(messages),
            Err(error) => break Err(error),
        }
    };
    match live {
        Ok(messages) => Ok(messages),
        Err(error) => {
            crate::logging::warn(&format!(
                "ACP: worker {child} transcript from the session store: {error:#}"
            ));
            let id = child.to_owned();
            tokio::task::spawn_blocking(move || stored_history(&id)).await?
        }
    }
}

/// A session's stored transcript, as the daemon would send it in `History`.
pub(in crate::cli::acp) fn stored_history(
    session_id: &str,
) -> Result<Vec<crate::protocol::HistoryMessage>> {
    let session = crate::session::Session::load(session_id)?;
    Ok(crate::session::render_messages(&session)
        .into_iter()
        .map(|message| crate::protocol::HistoryMessage {
            response_stats: None,
            role: message.role,
            content: message.content,
            tool_calls: (!message.tool_calls.is_empty()).then_some(message.tool_calls),
            tool_data: message.tool_data,
        })
        .collect())
}

impl AcpRuntime {
    /// Whether an attached session reported `child` as its swarm worker.
    pub(in crate::cli::acp) async fn is_reported_worker(&self, child: &str) -> bool {
        self.sessions
            .lock()
            .await
            .values()
            .any(|session| session.ext.reports_worker(child))
    }

    /// `session/load` (or resume) of a swarm worker: replay its transcript
    /// under its own id, read-only. Attaching would route the worker's tool
    /// approvals, environment and questions to this client, and a later
    /// `session/close` would interrupt it.
    pub(in crate::cli::acp) async fn replay_swarm_worker(
        &self,
        rpc_id: Value,
        child: String,
        replay: bool,
    ) -> Result<()> {
        match worker_history(&child).await {
            Ok(messages) => {
                if replay {
                    // A swarm worker gets no client mcpServers.
                    self.replay_history(&child, messages, &AcpMcpServers::new())
                        .await?;
                }
                self.write_result(rpc_id, json!({"_meta":{"jcode":{"readOnly":true}}}))
                    .await
            }
            Err(error) => {
                self.write_error_value(
                    rpc_id,
                    JSONRPC_SERVER_ERROR,
                    format!("No transcript for swarm worker '{child}': {error:#}"),
                )
                .await
            }
        }
    }
}
