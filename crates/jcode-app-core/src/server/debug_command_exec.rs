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

pub(super) async fn execute_debug_command(
    agent: Arc<Mutex<Agent>>,
    command: &str,
    debug_jobs: Arc<RwLock<HashMap<String, DebugJob>>>,
    server_identity: Option<&ServerIdentity>,
    interrupt_context: Option<DebugInterruptContext>,
) -> Result<String> {
    let trimmed = command.trim();

    if let Some(output) =
        maybe_start_async_debug_job(Arc::clone(&agent), trimmed, Arc::clone(&debug_jobs)).await?
    {
        return Ok(output);
    }

    if trimmed.starts_with("swarm_message:") {
        let msg = trimmed.strip_prefix("swarm_message:").unwrap_or("").trim();
        if msg.is_empty() {
            return Err(anyhow::anyhow!("swarm_message: requires content"));
        }

        let final_text = super::run_swarm_message(agent.clone(), msg).await?;
        return Ok(final_text);
    }

    if trimmed.starts_with("message:") {
        let msg = trimmed.strip_prefix("message:").unwrap_or("").trim();
        if let Some(timeout_secs) = debug_message_timeout_secs() {
            return run_debug_message_with_timeout(agent, msg, timeout_secs).await;
        }
        let mut agent = agent.lock().await;
        let output = agent.run_once_capture(msg).await?;
        return Ok(output);
    }

    if trimmed.starts_with("queue_interrupt:") {
        let content = trimmed
            .strip_prefix("queue_interrupt:")
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            return Err(anyhow::anyhow!("queue_interrupt: requires content"));
        }
        let agent = agent.lock().await;
        agent.queue_soft_interrupt(
            content.to_string(),
            Vec::new(),
            false,
            SoftInterruptSource::User,
        );
        return Ok("queued".to_string());
    }

    if trimmed.starts_with("queue_interrupt_urgent:") {
        let content = trimmed
            .strip_prefix("queue_interrupt_urgent:")
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            return Err(anyhow::anyhow!("queue_interrupt_urgent: requires content"));
        }
        let agent = agent.lock().await;
        agent.queue_soft_interrupt(
            content.to_string(),
            Vec::new(),
            true,
            SoftInterruptSource::User,
        );
        return Ok("queued (urgent)".to_string());
    }

    if trimmed.starts_with("tool:") {
        let raw = trimmed.strip_prefix("tool:").unwrap_or("").trim();
        if raw.is_empty() {
            return Err(anyhow::anyhow!("tool: requires a tool name"));
        }
        let mut parts = raw.splitn(2, |c: char| c.is_whitespace());
        let name = parts.next().unwrap_or("").trim();
        let input_raw = parts.next().unwrap_or("").trim();
        let input = if input_raw.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str::<serde_json::Value>(input_raw)?
        };
        let agent = agent.lock().await;
        let output = agent.execute_tool(name, input).await?;
        let payload = serde_json::json!({
            "output": output.output,
            "title": output.title,
            "metadata": output.metadata,
        });
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "history" {
        let agent = agent.lock().await;
        let history = agent.get_history();
        return Ok(serde_json::to_string_pretty(&history).unwrap_or_else(|_| "[]".to_string()));
    }

    if trimmed == "tools" {
        let agent = agent.lock().await;
        let tools = agent.tool_names().await;
        return Ok(serde_json::to_string_pretty(&tools).unwrap_or_else(|_| "[]".to_string()));
    }

    if trimmed == "tools:full" {
        let agent = agent.lock().await;
        let definitions = agent.tool_definitions_for_debug().await;
        return Ok(serde_json::to_string_pretty(&definitions).unwrap_or_else(|_| "[]".to_string()));
    }

    if trimmed == "mcp" || trimmed == "mcp:servers" {
        let agent = agent.lock().await;
        let tool_names = agent.tool_names().await;
        let mut connected: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in tool_names {
            if let Some(rest) = name.strip_prefix("mcp__") {
                let mut parts = rest.splitn(2, "__");
                if let (Some(server), Some(tool)) = (parts.next(), parts.next()) {
                    connected
                        .entry(server.to_string())
                        .or_default()
                        .push(tool.to_string());
                }
            }
        }
        for tools in connected.values_mut() {
            tools.sort();
        }
        let connected_servers: Vec<String> = connected.keys().cloned().collect();

        let config = McpConfig::load();
        let config_path = if let Ok(jcode_dir) = crate::storage::jcode_dir() {
            let path = jcode_dir.join("mcp.json");
            if path.exists() {
                Some(path.to_string_lossy().to_string())
            } else {
                None
            }
        } else {
            None
        };
        let mut configured_servers: Vec<String> = config.servers.keys().cloned().collect();
        configured_servers.sort();

        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "config_path": config_path,
            "configured_servers": configured_servers,
            "connected_servers": connected_servers,
            "connected_tools": connected,
        }))
        .unwrap_or_else(|_| "{}".to_string()));
    }

    if trimmed == "mcp:tools" {
        let agent = agent.lock().await;
        let tool_names = agent.tool_names().await;
        let mcp_tools: Vec<&str> = tool_names
            .iter()
            .filter(|name| name.starts_with("mcp__"))
            .map(|name| name.as_str())
            .collect();
        return Ok(serde_json::to_string_pretty(&mcp_tools).unwrap_or_else(|_| "[]".to_string()));
    }

    if let Some(rest) = trimmed.strip_prefix("mcp:connect:") {
        let (server_name, config_json) = match rest.find(' ') {
            Some(idx) => (rest[..idx].trim(), &rest[idx + 1..]),
            None => {
                return Err(anyhow::anyhow!(
                    "Usage: mcp:connect:<server> {{\"command\":\"...\",\"args\":[...]}}"
                ));
            }
        };
        let mut input: serde_json::Value = serde_json::from_str(config_json)
            .map_err(|e| anyhow::anyhow!("Invalid JSON: {}", e))?;
        input["action"] = serde_json::json!("connect");
        input["server"] = serde_json::json!(server_name);
        let agent = agent.lock().await;
        let result = agent.execute_tool("mcp", input).await?;
        return Ok(result.output);
    }

    if let Some(server_name) = trimmed.strip_prefix("mcp:disconnect:") {
        let server_name = server_name.trim();
        let input = serde_json::json!({"action": "disconnect", "server": server_name});
        let agent = agent.lock().await;
        let result = agent.execute_tool("mcp", input).await?;
        return Ok(result.output);
    }

    if trimmed == "mcp:reload" {
        let input = serde_json::json!({"action": "reload"});
        let mut agent = agent.lock().await;
        let result = agent.execute_tool("mcp", input).await?;
        agent.unlock_tools();
        return Ok(result.output);
    }

    if let Some(rest) = trimmed.strip_prefix("mcp:call:") {
        let (tool_path, args_json) = match rest.find(' ') {
            Some(idx) => (rest[..idx].trim(), rest[idx + 1..].trim()),
            None => (rest.trim(), "{}"),
        };
        let mut parts = tool_path.splitn(2, ':');
        let server = parts.next().unwrap_or("");
        let tool = parts
            .next()
            .ok_or_else(|| anyhow::anyhow!("Usage: mcp:call:<server>:<tool> <json>"))?;
        let tool_name = format!("mcp__{}__{}", server, tool);
        let input: serde_json::Value =
            serde_json::from_str(args_json).map_err(|e| anyhow::anyhow!("Invalid JSON: {}", e))?;
        let agent = agent.lock().await;
        let result = agent.execute_tool(&tool_name, input).await?;
        return Ok(result.output);
    }

    if trimmed == "cancel" {
        let content = "[CANCELLED] Generation cancelled via debug socket".to_string();
        let mut delivered_without_agent_lock = false;

        if let Some(control) = match &interrupt_context {
            Some(ctx) => ctx.control_handle().await,
            None => None,
        } {
            let _queued = control.queue_soft_interrupt(
                content.clone(),
                Vec::new(),
                true,
                SoftInterruptSource::User,
            );
            control.request_cancel();
            delivered_without_agent_lock = true;
        }

        if !delivered_without_agent_lock {
            let agent = agent.lock().await;
            agent.queue_soft_interrupt(content, Vec::new(), true, SoftInterruptSource::User);
            agent.request_graceful_shutdown();
        }
        return Ok(serde_json::json!({
            "status": "cancel_queued",
            "message": "Cancel signal sent - running generation should stop promptly"
        })
        .to_string());
    }

    if trimmed == "clear" || trimmed == "clear_history" {
        let mut agent = agent.lock().await;
        agent.clear();
        return Ok(serde_json::json!({
            "status": "cleared",
            "message": "Conversation history cleared"
        })
        .to_string());
    }

    diagnostics::execute(agent, trimmed, server_identity).await
}

#[cfg(test)]
mod tests;
