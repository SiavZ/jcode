// Purpose: Resolve permissions, forward native tool calls and correlate result ownership with the active child.
// Invariants: Reject orphaned requests and reply to each pending MCP call with its original id.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
use anyhow::Result;
use jcode_message_types::{StreamEvent, ToolDefinition};
use jcode_provider_core::{CLAUDE_MCP_REQUEST_PREFIX, NativeToolResult};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use super::TurnEnd;
use crate::control::{self, McpAction};
use crate::history::NativeHistory;
use crate::process::ChildHandle;

/// Bridged jcode tool calls awaiting results: call id -> (control request id, MCP JSON-RPC id).
pub(super) type PendingTools = HashMap<String, (String, Value)>;

/// Answer one CLI -> host control request. Returns events for the consumer.
/// `approval` is the client approver, the turn's consumer, whose closing
/// rejects a pending approval, and the session's own permission mode, which
/// decides when the client cannot answer.
pub(super) async fn handle_control(
    child: &Arc<ChildHandle>,
    line: &Value,
    tools: &[ToolDefinition],
    permission_mode: &str,
    approval: Option<(
        &jcode_provider_core::ToolApprover,
        &mpsc::Sender<Result<StreamEvent>>,
        &str,
    )>,
    pending_tools: &mut PendingTools,
) -> Vec<StreamEvent> {
    let request_id = line
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let request = line.get("request").cloned().unwrap_or(Value::Null);
    let subtype = request.get("subtype").and_then(Value::as_str).unwrap_or("");
    let mut events = Vec::new();
    let reply = match subtype {
        "can_use_tool" => {
            let tool_name = request
                .get("tool_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let input = request.get("input").cloned().unwrap_or_else(|| json!({}));
            let mut decision =
                control::decide_permission_with_tools(permission_mode, tool_name, &input, tools);
            if let Some((approver, out, own_permission_mode)) = approval
                && decision.reason == control::APPROVAL_UNAVAILABLE
            {
                let tool_call_id = request
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or(&request_id)
                    .to_string();
                let answer = tokio::select! {
                    answer = approver(tool_call_id, tool_name.to_string(), input.clone()) => answer,
                    _ = out.closed() => Some(false),
                };
                decision = match answer {
                    Some(allowed) => control::client_decision(allowed, &input),
                    None => control::decide_permission_with_tools(
                        own_permission_mode,
                        tool_name,
                        &input,
                        tools,
                    ),
                };
            }
            jcode_base::logging::info(&format!(
                "Claude Code permission: {tool_name} -> {} ({})",
                if decision.allow { "allow" } else { "deny" },
                decision.reason
            ));
            if let Some(plan) = decision.captured_plan {
                events.push(StreamEvent::TextDelta(format!("\n\n{plan}\n")));
            }
            control::control_success(&request_id, decision.response)
        }
        "mcp_message" => {
            let message = request.get("message").cloned().unwrap_or(Value::Null);
            match control::handle_mcp_message_with_file_tools(
                &message,
                tools,
                &child.launch.spec.host_file_tools,
            ) {
                McpAction::Reply(reply) => {
                    control::control_success(&request_id, control::mcp_response_body(reply))
                }
                McpAction::CallTool {
                    jsonrpc_id,
                    tool_name,
                    arguments,
                } => {
                    // Keep the callback distinct from the transcript, but stable across retries.
                    let tool_id = message
                        .pointer("/params/_meta/claudecode~1toolUseId")
                        .and_then(Value::as_str)
                        .unwrap_or(&request_id);
                    let call_id = format!("{CLAUDE_MCP_REQUEST_PREFIX}{tool_id}");
                    if tool_id.trim().is_empty() || pending_tools.contains_key(&call_id) {
                        control::control_error(&request_id, "Empty or duplicate MCP tool call ID")
                    } else {
                        pending_tools.insert(call_id.clone(), (request_id, jsonrpc_id));
                        events.push(StreamEvent::NativeToolCall {
                            request_id: call_id,
                            tool_name,
                            input: arguments,
                        });
                        return events;
                    }
                }
            }
        }
        other => match control::simple_control_answer(other) {
            Some(Ok(body)) => control::control_success(&request_id, body),
            Some(Err(error)) => control::control_error(&request_id, &error),
            None => return events,
        },
    };
    if let Err(err) = child.send(&reply).await {
        jcode_base::logging::warn(&format!("Claude Code: control reply failed: {err}"));
    }
    events
}

pub(super) async fn answer_tool_call(
    child: &Arc<ChildHandle>,
    pending_tools: &mut PendingTools,
    result: NativeToolResult,
) {
    let Some((control_id, jsonrpc_id)) = pending_tools.remove(&result.request_id) else {
        jcode_base::logging::debug(&format!(
            "Claude Code: dropping tool result for unknown request {}",
            result.request_id
        ));
        return;
    };
    let reply = control::control_success(
        &control_id,
        control::mcp_response_body(control::mcp_tool_result(&jsonrpc_id, &result)),
    );
    if let Err(err) = child.send(&reply).await {
        jcode_base::logging::warn(&format!("Claude Code: tool result reply failed: {err}"));
    }
}

/// Whether a `result` line ends the prompt `turn_uuid`.
pub(super) fn names_turn(line: &Value, turn_uuid: &str) -> bool {
    line["user_message_uuids"]
        .as_array()
        .is_some_and(|uuids| uuids.iter().any(|u| u.as_str() == Some(turn_uuid)))
}

/// How long a usage-limited turn waits for the CLI to end it itself (the real
/// CLI does within milliseconds) before jcode interrupts it.
pub(super) const LIMIT_RESULT_WAIT: Duration = Duration::from_secs(1);

/// Emit a status heartbeat after this much silence so long tool runs do not
/// look stalled.
pub(super) const HEARTBEAT_AFTER: Duration = Duration::from_secs(30);

/// Whether a `result` line ends the turn of prompt `owner` (`None`: any turn).
/// Once the CLI has named a prompt on a result, one naming none is the CLI's
/// own follow-up turn, never a prompt's.
pub(super) fn result_is_ours(child: &ChildHandle, line: &Value, owner: Option<&str>) -> bool {
    let uuids = line["user_message_uuids"]
        .as_array()
        .filter(|uuids| !uuids.is_empty());
    if uuids.is_some() {
        child.note_labelled_result();
    }
    match (owner, uuids) {
        (None, _) => true,
        (Some(owner), Some(uuids)) => uuids.iter().any(|u| u.as_str() == Some(owner)),
        (Some(_), None) => !child.labels_results(),
    }
}

/// A repeated rejection sends no `rate_limit_event`, so its turn ends at the
/// result like a finished one. It ended on a usage limit all the same.
pub(super) fn limited_end(end: TurnEnd, rate_limited: bool, history: &NativeHistory) -> TurnEnd {
    if end == TurnEnd::Finished && rate_limited && history.errored() {
        TurnEnd::RateLimited
    } else {
        end
    }
}

/// Answer every bridged jcode tool call still open with an error.
pub(super) async fn refuse_pending_tools(
    child: &Arc<ChildHandle>,
    pending_tools: &mut PendingTools,
    reason: &str,
) {
    for (call_id, (control_id, jsonrpc_id)) in pending_tools.drain() {
        let reply = control::control_success(
            &control_id,
            control::mcp_response_body(control::mcp_tool_result(
                &jsonrpc_id,
                &NativeToolResult::error(call_id, reason.into()),
            )),
        );
        if child.send(&reply).await.is_err() {
            jcode_base::logging::warn("Claude Code: could not refuse pending tool calls");
            break;
        }
    }
}
