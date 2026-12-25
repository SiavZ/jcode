// Purpose: Encode correlated replies and evaluate permission, discovery and SDK tool requests.
// Invariants: Default to restrictive decisions and expose only eligible tools through the Jcode server.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// └── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
//! Control-channel answers (CLI -> host requests) and the in-process `jcode`
//! SDK MCP server.
//!
//! Everything here is pure: the turn driver feeds parsed requests in and
//! writes the returned JSON back to the child's stdin. `tools/call` is the
//! only asynchronous request and is surfaced as [`McpAction::CallTool`].

use jcode_message_types::ToolDefinition;
use jcode_provider_core::NativeToolResult;
use serde_json::{Value, json};

use crate::translate::JCODE_MCP_PREFIX;

/// Name of the SDK MCP server jcode registers with Claude Code.
pub const JCODE_MCP_SERVER: &str = "jcode";

/// Native duplicates, unless explicitly replaced by a ready host editor.
pub const NATIVE_DUPLICATE_TOOLS: &[&str] = &[
    "bash",
    "read",
    "write",
    "edit",
    "multiedit",
    "glob",
    "grep",
    "ls",
    "webfetch",
    "websearch",
    "todowrite",
    "todoread",
    "subagent",
    "task",
    "apply_patch",
    "patch",
    "replace",
    "notebook",
    "notebookedit",
    "batch",
    "invalid",
];

/// Message returned when Claude tries to leave plan mode on its own.
pub const PLAN_CAPTURED_MESSAGE: &str = "The client captured your proposed plan. Stop here and wait for the user's feedback before implementing anything.";

/// Message returned when Claude asks an interactive multiple-choice question.
pub const ASK_USER_DENIED_MESSAGE: &str = "jcode cannot show interactive questions in Claude Code mode. Ask the user the question directly in your reply and stop so they can answer.";

/// Message returned for AskUserQuestion while jcode's own `ask_user` tool,
/// which takes the same input, can show the questions in an attached TUI.
pub const ASK_USER_REDIRECT_MESSAGE: &str = "Ask with the mcp__jcode__ask_user tool instead. It takes the same questions input and shows them to the user.";

/// Whether a jcode tool should be offered to Claude Code over MCP.
pub fn is_exposed_tool(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    !lower.is_empty() && !NATIVE_DUPLICATE_TOOLS.contains(&lower.as_str())
}

/// jcode tools to offer over MCP, in the order jcode passed them.
pub fn exposed_tools(tools: &[ToolDefinition]) -> Vec<&ToolDefinition> {
    exposed_tools_with_file_tools(tools, &[])
}

pub(crate) fn exposed_tools_with_file_tools<'a>(
    tools: &'a [ToolDefinition],
    host_file_tools: &[String],
) -> Vec<&'a ToolDefinition> {
    tools
        .iter()
        .filter(|t| is_exposed_tool(&t.name) || host_file_tools.contains(&t.name))
        .collect()
}

/// `{"type":"control_request",...}` written by the host.
pub fn control_request(request_id: &str, request: Value) -> Value {
    json!({"type": "control_request", "request_id": request_id, "request": request})
}

/// Successful control response.
pub fn control_success(request_id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response}
    })
}

/// Failed control response.
pub fn control_error(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "error", "request_id": request_id, "error": error}
    })
}

/// `initialize` control request body.
pub fn initialize_request(expose_mcp: bool, append_system_prompt: &str) -> Value {
    let mut request = json!({"subtype": "initialize"});
    if expose_mcp {
        request["sdkMcpServers"] = json!([JCODE_MCP_SERVER]);
    }
    if !append_system_prompt.trim().is_empty() {
        request["appendSystemPrompt"] = json!(append_system_prompt);
    }
    request
}

/// Callback id of the [`agent_hooks`] hook.
const AGENT_HOOK_ID: &str = "jcode-agent-foreground";

/// Message returned when Claude starts a background `Agent` in a T3 Code session.
pub const BACKGROUND_AGENT_DENIED_MESSAGE: &str = "Use mcp__t3-code__delegate_task for a background agent, or call Agent with run_in_background:false.";

/// Message returned when Claude continues a finished agent in a T3 Code session.
pub const FINISHED_AGENT_DENIED_MESSAGE: &str = "That agent has finished; a message would resume it in the background. Call Agent with run_in_background:false and tell the new agent what it needs from the earlier one, or use mcp__t3-code__delegate_task for a background agent.";

/// `hooks` of the `initialize` request that keep native agents in the
/// foreground. A hook, because `bypassPermissions` never asks `can_use_tool`
/// about `Agent`. The CLI also applies the matcher to the older name `Task`.
/// `SendMessage` to a finished agent runs it again in the background, with no
/// `Agent` call.
pub fn agent_hooks() -> Value {
    let hook = |tool| json!({"matcher": tool, "hookCallbackIds": [AGENT_HOOK_ID]});
    json!({"PreToolUse": [hook("Agent"), hook("SendMessage")]})
}

/// Answer a `hook_callback` request. `{}` leaves the tool call as it is, which
/// is also the answer to any callback this cannot read. `running` tells whether
/// the agent with that id runs, when it is known.
pub fn hook_answer(request: &Value, running: impl Fn(&str) -> Option<bool>) -> Value {
    let Some(input) = request["input"]["tool_input"]
        .as_object()
        .filter(|_| request["callback_id"] == AGENT_HOOK_ID)
    else {
        return json!({});
    };
    let deny = |reason: &str| {
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }})
    };
    if request["input"]["tool_name"] == "SendMessage" {
        let to = input.get("to").and_then(Value::as_str).unwrap_or("");
        // An id nobody reports as running is of an agent that finished earlier.
        let finished = running(to).map_or_else(|| is_agent_id(to), |running| !running);
        if !finished {
            return json!({});
        }
        return match agent_transcript(&request["input"], to) {
            Some(path) => deny(&format!(
                "{FINISHED_AGENT_DENIED_MESSAGE} The earlier agent's full transcript is {}; have the new agent read it first.",
                path.display()
            )),
            None => deny(FINISHED_AGENT_DENIED_MESSAGE),
        };
    }
    match input.get("run_in_background") {
        // Unset, the CLI picks the background.
        None => {
            let mut input = input.clone();
            input.insert("run_in_background".into(), false.into());
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": input}})
        }
        Some(Value::Bool(true)) => deny(BACKGROUND_AGENT_DENIED_MESSAGE),
        Some(_) => json!({}),
    }
}

/// The CLI names its agents `a` and 16 hex digits; peers and teammates differ.
fn is_agent_id(to: &str) -> bool {
    to.len() == 17 && to.starts_with('a') && to.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Where the CLI keeps what the agent `id` did: beside the session's own
/// transcript, which every hook input names.
fn agent_transcript(hook_input: &Value, id: &str) -> Option<std::path::PathBuf> {
    let session = std::path::Path::new(hook_input["transcript_path"].as_str()?);
    let path = session
        .with_extension("")
        .join(format!("subagents/agent-{id}.jsonl"));
    (is_agent_id(id) && path.is_file()).then_some(path)
}

/// Outcome of a `can_use_tool` request.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionDecision {
    pub allow: bool,
    /// Response body for the control response.
    pub response: Value,
    /// Short reason for the log.
    pub reason: &'static str,
    /// Plan markdown captured from `ExitPlanMode`, shown to the user.
    pub captured_plan: Option<String>,
}

fn allow(input: &Value, reason: &'static str) -> PermissionDecision {
    PermissionDecision {
        allow: true,
        response: json!({"behavior": "allow", "updatedInput": input}),
        reason,
        captured_plan: None,
    }
}

fn deny(message: &str, reason: &'static str) -> PermissionDecision {
    PermissionDecision {
        allow: false,
        response: json!({"behavior": "deny", "message": message}),
        reason,
        captured_plan: None,
    }
}

/// Reason of a decision that an attached client may answer instead.
pub const APPROVAL_UNAVAILABLE: &str = "approval unavailable";

/// The attached client's answer to a `can_use_tool` request.
pub fn client_decision(allowed: bool, input: &Value) -> PermissionDecision {
    if allowed {
        allow(input, "client approved")
    } else {
        deny("The user rejected this tool call.", "client rejected")
    }
}

/// Decide a `can_use_tool` request.
///
/// Claude Code only asks for tools its own settings did not pre-approve.
/// jcode has no interactive approval hook here. Only explicit bypass allows
/// arbitrary native tools. `acceptEdits` allows native file-edit tools, while
/// all other native requests fail closed. MCP tools retain jcode's own policy.
pub fn decide_permission(
    permission_mode: &str,
    tool_name: &str,
    input: &Value,
) -> PermissionDecision {
    if tool_name.starts_with(JCODE_MCP_PREFIX) {
        return allow(input, "jcode tool (jcode applies its own policy)");
    }
    match tool_name {
        "ExitPlanMode" => {
            let mut decision = deny(PLAN_CAPTURED_MESSAGE, "plan captured");
            decision.captured_plan = input
                .get("plan")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|p| !p.trim().is_empty());
            return decision;
        }
        "AskUserQuestion" => return deny(ASK_USER_DENIED_MESSAGE, "interactive question"),
        _ => {}
    }
    match crate::settings::launch_args::normalize_permission_mode(permission_mode) {
        "dontAsk" => deny(
            &format!("{tool_name} is not pre-approved and permission_mode is dontAsk."),
            "dontAsk mode",
        ),
        "plan" => deny(
            &format!("{tool_name} is not allowed in plan mode. Present a plan instead."),
            "plan mode",
        ),
        "bypassPermissions" => allow(input, "bypassPermissions mode"),
        "acceptEdits" if matches!(tool_name, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") => {
            allow(input, "acceptEdits mode (native edit tool)")
        }
        _ => deny(
            &format!(
                "{tool_name} requires approval, but no interactive approval hook is available."
            ),
            APPROVAL_UNAVAILABLE,
        ),
    }
}

/// [`decide_permission`], except that AskUserQuestion is redirected to
/// jcode's `ask_user` tool whenever it is among the offered tools.
pub fn decide_permission_with_tools(
    permission_mode: &str,
    tool_name: &str,
    input: &Value,
    tools: &[ToolDefinition],
) -> PermissionDecision {
    if tool_name == "AskUserQuestion" && tools.iter().any(|tool| tool.name == "ask_user") {
        return deny(
            ASK_USER_REDIRECT_MESSAGE,
            "interactive question (use ask_user)",
        );
    }
    decide_permission(permission_mode, tool_name, input)
}

/// What the driver must do with an SDK MCP message.
#[derive(Debug, Clone, PartialEq)]
pub enum McpAction {
    /// Reply immediately with this JSON-RPC message.
    Reply(Value),
    /// Run a jcode tool, then reply via [`mcp_tool_result`].
    CallTool {
        jsonrpc_id: Value,
        tool_name: String,
        arguments: Value,
    },
}

fn jsonrpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn jsonrpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Handle one JSON-RPC message for the `jcode` SDK MCP server.
pub fn handle_mcp_message(message: &Value, tools: &[ToolDefinition]) -> McpAction {
    handle_mcp_message_with_file_tools(message, tools, &[])
}

pub(crate) fn handle_mcp_message_with_file_tools(
    message: &Value,
    tools: &[ToolDefinition],
    host_file_tools: &[String],
) -> McpAction {
    let id = message.get("id").cloned().unwrap_or(json!(0));
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            McpAction::Reply(jsonrpc_result(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": JCODE_MCP_SERVER, "version": env!("CARGO_PKG_VERSION")},
                }),
            ))
        }
        m if m.starts_with("notifications/") => McpAction::Reply(jsonrpc_result(&id, json!({}))),
        "ping" => McpAction::Reply(jsonrpc_result(&id, json!({}))),
        "tools/list" => {
            let list: Vec<Value> = exposed_tools_with_file_tools(tools, host_file_tools)
                .into_iter()
                .map(|tool| {
                    let schema = if tool.input_schema.is_object() {
                        tool.input_schema.clone()
                    } else {
                        json!({"type": "object", "properties": {}})
                    };
                    let mut entry = json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": schema,
                    });
                    // These replace the native Edit/Write the child is denied; deferred
                    // behind tool search, the model edits through Bash scripts instead.
                    if host_file_tools.contains(&tool.name) {
                        entry["_meta"] = json!({"anthropic/alwaysLoad": true});
                    }
                    entry
                })
                .collect();
            McpAction::Reply(jsonrpc_result(&id, json!({"tools": list})))
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !exposed_tools_with_file_tools(tools, host_file_tools)
                .iter()
                .any(|t| t.name == name)
            {
                return McpAction::Reply(jsonrpc_result(
                    &id,
                    json!({
                        "content": [{"type": "text", "text": format!("Unknown jcode tool: {name}")}],
                        "isError": true,
                    }),
                ));
            }
            McpAction::CallTool {
                jsonrpc_id: id,
                tool_name: name,
                arguments: params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            }
        }
        other => McpAction::Reply(jsonrpc_error(
            &id,
            -32601,
            &format!("Method not found: {other}"),
        )),
    }
}

/// JSON-RPC reply for a finished `tools/call`.
pub fn mcp_tool_result(jsonrpc_id: &Value, result: &NativeToolResult) -> Value {
    let text = result
        .result
        .output
        .as_deref()
        .or(result.result.error.as_deref())
        .unwrap_or("");
    let mut content = vec![json!({"type": "text", "text": text})];
    for image in &result.images {
        if let Some(label) = &image.label {
            content.push(json!({"type": "text", "text": label}));
        }
        content.push(json!({
            "type": "image", "data": image.data, "mimeType": image.media_type
        }));
    }
    jsonrpc_result(
        jsonrpc_id,
        json!({"content": content, "isError": result.is_error}),
    )
}

/// Control response body wrapping an MCP reply.
pub fn mcp_response_body(message: Value) -> Value {
    json!({"mcp_response": message})
}

/// Immediate answer for control requests that need no driver state, or
/// `None` for `can_use_tool` and `mcp_message`. `hook_callback` never gets
/// here: the stdout router answers it with [`hook_answer`].
pub fn simple_control_answer(subtype: &str) -> Option<Result<Value, String>> {
    match subtype {
        "elicitation" => Some(Ok(json!({"action": "decline"}))),
        "request_user_dialog" => Some(Ok(json!({"behavior": "cancelled"}))),
        "can_use_tool" | "mcp_message" => None,
        other => Some(Err(format!("Unsupported control request: {other}"))),
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
