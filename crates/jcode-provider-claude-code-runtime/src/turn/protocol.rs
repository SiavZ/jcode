// Purpose: Resolve permissions, forward native tool calls and correlate result ownership with the active child.
// Invariants: Reject orphaned requests and reply to each pending MCP call with its original id.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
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
use super::approval::{Approval, TurnApproval};
use crate::control::{self, McpAction};
use crate::process::{self, ChildEvent, ChildHandle, INTERRUPT_GRACE};

/// How long the last output of a CLI that cannot read any more is waited for.
pub(super) const EXIT_WAIT: Duration = Duration::from_secs(2);

/// What became of writing a prompt.
pub(super) enum Written {
    Whole,
    /// The CLI is gone, or closed its input, and did not read it.
    Unread,
    /// It stopped reading in the middle, or the user stopped the turn there.
    Cut(TurnEnd),
}

pub(super) async fn write_prompt(
    child: &ChildHandle,
    line: &Value,
    out: &mpsc::Sender<Result<StreamEvent>>,
) -> Written {
    if !child.is_alive() {
        return Written::Unread;
    }
    let write = tokio::time::timeout(process::WRITE_LIMIT, child.write(line));
    let end = tokio::select! {
        biased;
        written = write => match written {
            Ok(Ok(())) => return Written::Whole,
            Ok(Err(err)) => {
                jcode_base::logging::warn(&format!("Claude Code: prompt write incomplete: {err:#}"));
                TurnEnd::Exited("Claude Code input delivery uncertain".into())
            }
            Err(_) => TurnEnd::Exited(process::UNREAD.into()),
        },
        _ = out.closed() => TurnEnd::Cancelled,
    };
    // Half a line may be in the pipe, and the next one would join it.
    child.shutdown().await;
    Written::Cut(end)
}

/// Bridged jcode tool calls awaiting results: call id -> (control request id, MCP JSON-RPC id).
pub(super) type PendingTools = HashMap<String, (String, Value)>;

/// Answer one CLI -> host control request. Returns events for the consumer.
/// `approval` comes with the turn's consumer, whose closing rejects a pending
/// approval. Without it nothing is approved.
pub(super) async fn handle_control(
    child: &Arc<ChildHandle>,
    line: &Value,
    tools: &[ToolDefinition],
    approval: Option<(&TurnApproval, &mpsc::Sender<Result<StreamEvent>>)>,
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
            // Read per request: a client may have started to answer.
            let (approval, out) = match approval {
                Some((approval, out)) => (approval.now(out).await, Some(out)),
                None => (Approval::default(), None),
            };
            let mut decision =
                control::decide_permission_with_tools(approval.mode, tool_name, &input, tools);
            if let Some((approver, out)) = approval.approver.as_ref().zip(out)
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
                        approval.own_mode,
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

/// Stop the running turn. Returns whether the child can be reused.
pub(super) async fn interrupt(
    child: &Arc<ChildHandle>,
    line_rx: &mut mpsc::UnboundedReceiver<ChildEvent>,
    pending_tools: &mut PendingTools,
    owner: Option<&str>,
    waiting: bool,
) -> bool {
    // Unblock tool calls jcode will no longer answer.
    refuse_pending_tools(child, pending_tools, "Cancelled by the user.").await;
    let request_id = format!("jcode-interrupt-{}", uuid::Uuid::new_v4());
    if child
        .send(&control::control_request(
            &request_id,
            json!({"subtype": "interrupt"}),
        ))
        .await
        .is_err()
    {
        child.shutdown().await;
        return false;
    }
    match await_result(child, line_rx, owner, waiting, INTERRUPT_GRACE).await {
        Some(usable) => usable,
        None => {
            jcode_base::logging::warn(
                "Claude Code: turn did not stop after interrupt; restarting the CLI",
            );
            child.shutdown().await;
            false
        }
    }
}

/// Wait up to `grace` for the `result` of `owner`'s turn (any turn's when
/// `None`), refusing new requests meanwhile. While `waiting` (the prompt is
/// queued or unacknowledged), only a result naming it counts. `Some(usable)`
/// when the turn ended or the child exited, `None` on timeout.
pub(super) async fn await_result(
    child: &Arc<ChildHandle>,
    line_rx: &mut mpsc::UnboundedReceiver<ChildEvent>,
    owner: Option<&str>,
    mut waiting: bool,
    grace: Duration,
) -> Option<bool> {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        match tokio::time::timeout_at(deadline, line_rx.recv()).await {
            // A held self-started turn's result is not a prompt's.
            Ok(Some(ChildEvent::SelfStarted(line)))
                if owner.is_some() && line["type"] == "result" => {}
            Ok(Some(ChildEvent::Line(line) | ChildEvent::SelfStarted(line))) => {
                match line.get("type").and_then(Value::as_str) {
                    Some("result")
                        if result_is_ours(child, &line, owner)
                            && (!waiting || owner.is_some_and(|uuid| names_turn(&line, uuid))) =>
                    {
                        return Some(true);
                    }
                    Some("command_lifecycle")
                        if owner.is_some_and(|uuid| line["command_uuid"] == uuid)
                            && (line["state"] == "started" || line["state"] == "queued") =>
                    {
                        child.note_prompt_acknowledged();
                        waiting = line["state"] == "queued";
                    }
                    // A prompt still queued behind Claude Code's own turn may
                    // be dropped with no result of its own.
                    Some("command_lifecycle")
                        if owner.is_some_and(|uuid| line["command_uuid"] == uuid)
                            && line["state"] == "cancelled" =>
                    {
                        return Some(true);
                    }
                    Some("control_request") => {
                        // Deny anything new while the turn winds down.
                        let mut ignored = HashMap::new();
                        let request = line.get("request").cloned().unwrap_or(Value::Null);
                        if request.get("subtype").and_then(Value::as_str) == Some("can_use_tool") {
                            let request_id =
                                line.get("request_id").and_then(Value::as_str).unwrap_or("");
                            let denial = control::control_success(
                                request_id,
                                json!({"behavior": "deny", "message": "Cancelled by the user."}),
                            );
                            if let Err(err) = child.send(&denial).await {
                                jcode_base::logging::warn(&format!(
                                    "Claude Code: could not deny a late request: {err}"
                                ));
                            }
                        } else {
                            handle_control(child, &line, &[], None, &mut ignored).await;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Some(ChildEvent::Exited(_))) | Ok(None) => return Some(false),
            Err(_) => return None,
        }
    }
}
