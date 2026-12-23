// Purpose: Resolve live debug targets and run timed messages or cancellation through session control handles.
// Invariants: Reject dead or ambiguous default sessions and abort a message task when its configured timeout expires.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/commands.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/tests.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/commands.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/tests.rs
// └── crates/jcode-app-core/src/server/debug_tests/debug_execution_tests.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use super::debug_jobs::{DebugJob, maybe_start_async_debug_job};
use super::{ServerIdentity, SessionControlHandle, SessionInterruptQueues};
use crate::agent::Agent;
mod diagnostics;
use crate::mcp::McpConfig;
use anyhow::Result;
use jcode_agent_runtime::{InterruptSignal, SoftInterruptSource};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};

use super::SessionAgents;

#[derive(Clone)]
pub(super) struct DebugInterruptContext {
    pub session_id: String,
    pub shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    pub soft_interrupt_queues: SessionInterruptQueues,
}

impl DebugInterruptContext {
    async fn control_handle(&self) -> Option<SessionControlHandle> {
        let queue = self
            .soft_interrupt_queues
            .read()
            .await
            .get(&self.session_id)
            .cloned()?;
        let signal = self
            .shutdown_signals
            .read()
            .await
            .get(&self.session_id)
            .cloned()?;
        Some(SessionControlHandle::cancel_only(
            self.session_id.clone(),
            queue,
            signal,
        ))
    }
}

pub(super) async fn resolve_debug_session(
    sessions: &SessionAgents,
    session_id: &Arc<RwLock<String>>,
    requested: Option<String>,
) -> Result<(String, Arc<Mutex<Agent>>)> {
    let sessions_guard = sessions.read().await;
    if let Some(id) = requested.filter(|id| !id.trim().is_empty()) {
        let agent = sessions_guard.get(&id).cloned().ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown session_id '{}'. Live sessions: {}",
                id,
                describe_live_session_ids(&sessions_guard)
            )
        })?;
        return Ok((id, agent));
    }
    drop(sessions_guard);

    let id = default_debug_session_id(sessions, session_id).await?;
    let sessions_guard = sessions.read().await;
    let agent = sessions_guard.get(&id).cloned().ok_or_else(|| {
        anyhow::anyhow!(
            "Session '{}' ended while resolving the debug target. Live sessions: {}",
            id,
            describe_live_session_ids(&sessions_guard)
        )
    })?;
    Ok((id, agent))
}

/// Resolve the session a debug command targets when it names none.
///
/// The server-wide "current session" is the id the most recent connection was
/// created with. A client that then resumes another session leaves that id
/// behind as a temporary, so it can name a session that no longer exists
/// (issue #1650: `agent:info` failed with a freshly minted dead id). Only a
/// live current session is used. Otherwise a sole live session is the
/// unambiguous default, and anything else is an error naming the valid ids.
pub(super) async fn default_debug_session_id(
    sessions: &SessionAgents,
    session_id: &Arc<RwLock<String>>,
) -> Result<String> {
    let current = session_id.read().await.clone();
    let sessions_guard = sessions.read().await;
    if !current.is_empty() && sessions_guard.contains_key(&current) {
        return Ok(current);
    }
    if sessions_guard.len() == 1
        && let Some(id) = sessions_guard.keys().next()
    {
        return Ok(id.clone());
    }
    if sessions_guard.is_empty() {
        return Err(anyhow::anyhow!(
            "No active session found. Connect a client or provide session_id."
        ));
    }
    Err(anyhow::anyhow!(
        "No active session found as the default target ({}). Provide session_id. Live sessions: {}",
        if current.is_empty() {
            "none recorded".to_string()
        } else {
            format!("last recorded session '{}' is no longer live", current)
        },
        describe_live_session_ids(&sessions_guard)
    ))
}

fn describe_live_session_ids(sessions: &HashMap<String, Arc<Mutex<Agent>>>) -> String {
    if sessions.is_empty() {
        return "none".to_string();
    }
    let mut ids: Vec<&str> = sessions.keys().map(String::as_str).collect();
    ids.sort_unstable();
    ids.join(", ")
}

pub(super) fn debug_message_timeout_secs() -> Option<u64> {
    let raw = jcode_env::var("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let secs = trimmed.parse::<u64>().ok()?;
    if secs == 0 { None } else { Some(secs) }
}

pub(super) async fn run_debug_message_with_timeout(
    agent: Arc<Mutex<Agent>>,
    msg: &str,
    timeout_secs: u64,
) -> Result<String> {
    let msg = msg.to_string();
    let mut handle = crate::runtime_activity::spawn(async move {
        let mut agent = agent.lock().await;
        agent.run_once_capture(&msg).await
    })
    .ok_or_else(|| anyhow::anyhow!("Runtime is upgrading; debug message not accepted"))?;

    tokio::select! {
        join_result = &mut handle => {
            match join_result {
                Ok(result) => result,
                Err(e) => Err(anyhow::anyhow!("debug message task failed: {}", e)),
            }
        }
        _ = tokio::time::sleep(Duration::from_secs(timeout_secs)) => {
            handle.abort();
            Err(anyhow::anyhow!(
                "debug message timed out after {}s",
                timeout_secs
            ))
        }
    }
}

mod commands;
pub(super) use commands::execute_debug_command;

#[cfg(test)]
mod tests;
