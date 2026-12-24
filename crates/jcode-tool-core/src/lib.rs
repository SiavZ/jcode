// Purpose: Define the async tool interface, execution context, client prompts and provider schema conversion.
// Invariants: Subcall IDs preserve the parent invocation with a length prefix. Schema conversion requires intent on object inputs and never injects accept_large_output.
// Outbound module/file tree:
// crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tool-core/src/lib.rs
// ├── ./crates/jcode-app-core/src/server/{comm_session_inherited_policy_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{args.rs, context.rs, history.rs, trace.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{tests.rs} ./crates/jcode-app-core/src/tool/apply_patch/{report.rs}
// ├── ./crates/jcode-app-core/src/tool/{ask_user.rs, ask_user_tests.rs, bash.rs, bash_destructive_gate.rs, bash_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{batch.rs, batch_tests.rs, bg.rs, bg_delivery_tests.rs, browser.rs, browser_fast.rs}
// ├── ./crates/jcode-app-core/src/tool/{browser_fast_live_tests.rs, browser_fast_tests.rs, browser_live_1743_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{browser_macos_live_tests.rs, browser_safari.rs, browser_session_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{browser_tests.rs, browser_user_browser_tests.rs, calendar.rs, calendar_http_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate.rs, communicate_tests.rs, conversation_search.rs, desktop_selfdev.rs}
// ├── ./crates/jcode-app-core/src/tool/{desktop_selfdev_tests.rs, gmail.rs, goal.rs, goal_tests.rs, large_output.rs, mcp.rs}
// ├── ./crates/jcode-app-core/src/tool/{mcp_ordering_tests.rs, mcp_remote_management_tests.rs, mcp_tests.rs, memory.rs}
// ├── ./crates/jcode-app-core/src/tool/{mod.rs, registry_lifecycle.rs, registry_lifecycle_tests.rs, registry_mcp.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_mcp_ready_tests.rs, registry_touched_paths.rs, remote_exec.rs}
// ├── ./crates/jcode-app-core/src/tool/{remote_exec_tests.rs, session_http_tests.rs, session_search.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search_part_03_tests.rs, tests_part_04.rs, todo.rs, todo_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{todo_name_tests.rs, todo_pause_tests.rs, todo_tests.rs, user_response.rs, webfetch.rs}
// ├── ./crates/jcode-app-core/src/tool/{websearch.rs, withheld_identity.rs, withheld_identity_bench.rs}
// ├── ./crates/jcode-app-core/src/tool/{withheld_identity_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{client_identity.rs, delete_gate.rs}
// ├── ./crates/jcode-app-core/src/tool/browser/{bridge.rs, dispatch.rs, firefox.rs}
// ├── ./crates/jcode-app-core/src/tool/browser_fast/{evidence.rs}
// ├── ./crates/jcode-app-core/src/tool/browser_tests/{targeting.rs} ./crates/jcode-app-core/src/tool/calendar/{actions.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{dispatch.rs} ./crates/jcode-app-core/src/tool/computer/{coverage_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/computer/{mod.rs, schema.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/gmail/{draft_merge_tests.rs} ./crates/jcode-app-core/src/tool/mcp/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/memory/{tests.rs} ./crates/jcode-app-core/src/tool/policy/{sandbox_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/registry_mcp/{readiness.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{connection.rs, worker.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/worker/{local.rs} ./crates/jcode-app-core/src/tool/selfdev/{build_queue.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{launch.rs, mod.rs, reload.rs, reload_manifest_tests.rs, setup.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{ui_diff.rs} ./crates/jcode-app-core/src/tool/session_search/{execution.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs} ./crates/jcode-app-core/src/tool/todo/{execution.rs}
// ├── ./crates/jcode-app-core/src/tool/todo/{schema.rs} ./crates/jcode-app-core/src/tool/todo_tests/{completion.rs}
// ├── ./crates/jcode-base/tests/{mcp_stdio_collision_integration.rs} ./crates/jcode-tui/src/tui/app/{turn.rs}
// └── ./crates/jcode-tui/src/tui/app/{turn_recovery_tests.rs} ./crates/jcode-tui/src/tui/app/turn/{execute.rs}
#![deny(unsafe_code)]
use anyhow::Result;
use async_trait::async_trait;
use jcode_agent_runtime::InterruptSignal;
use jcode_message_types::ToolDefinition;
use jcode_tool_types::ToolOutput;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Input key a caller sets to accept the token cost of an oversized result.
///
/// The context guard withholds any tool result too large for the remaining
/// context and states its token cost. Repeating the identical call, or setting
/// this key, spends that cost deliberately.
///
/// The key is deliberately absent from every tool schema: one more property on
/// every tool is paid on every request, while the refusal message that names
/// it is only shown when it is relevant.
pub const ACCEPT_LARGE_OUTPUT_KEY: &str = "accept_large_output";

/// Deliberately undescribed: the name says what it is, and a description here
/// would be repeated in every tool schema on every request.
pub fn intent_schema_property() -> Value {
    serde_json::json!({ "type": "string" })
}

/// Ensure a tool parameter schema declares the shared `intent` property and
/// marks it required. Applied centrally when converting tools to provider
/// definitions so every tool (including MCP proxies) asks the model for an
/// intent without each tool wiring it manually.
pub fn ensure_intent_in_schema(mut schema: Value) -> Value {
    let Some(object) = schema.as_object_mut() else {
        return schema;
    };
    // Only touch object-shaped parameter schemas.
    let is_object_schema = object
        .get("type")
        .and_then(|t| t.as_str())
        .map(|t| t == "object")
        .unwrap_or_else(|| object.contains_key("properties"));
    if !is_object_schema {
        return schema;
    }

    let properties = object
        .entry("properties")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Some(properties) = properties.as_object_mut() {
        properties
            .entry("intent")
            .or_insert_with(intent_schema_property);
    } else {
        return schema;
    }

    match object.get_mut("required") {
        Some(Value::Array(required)) => {
            if !required.iter().any(|v| v.as_str() == Some("intent")) {
                required.push(Value::String("intent".to_string()));
            }
        }
        _ => {
            object.insert(
                "required".to_string(),
                Value::Array(vec![Value::String("intent".to_string())]),
            );
        }
    }

    schema
}

/// A request for stdin input from a running command.
pub struct StdinInputRequest {
    pub request_id: String,
    pub prompt: String,
    pub is_password: bool,
    pub response_tx: tokio::sync::oneshot::Sender<String>,
}

/// Questions from the `ask_user` tool. `None` in the reply means the user
/// dismissed them; a dropped sender means no interactive user can answer.
pub struct AskUserInputRequest {
    pub request_id: String,
    pub tool_call_id: String,
    pub questions: Vec<jcode_message_types::ask_user::AskUserQuestion>,
    pub response_tx:
        tokio::sync::oneshot::Sender<Option<Vec<jcode_message_types::ask_user::AskUserAnswer>>>,
}

/// A tool call waiting for the attached client's approval. `None` or a
/// dropped sender means the client cannot answer: the session's own
/// permission policy decides, as if no client were attached.
pub struct ToolApprovalInputRequest {
    pub request_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub input: Value,
    pub response_tx: tokio::sync::oneshot::Sender<Option<bool>>,
}

/// A request a tool sends to the attached interactive client.
pub enum ClientInputRequest {
    Stdin(StdinInputRequest),
    AskUser(AskUserInputRequest),
    /// The `ask_user` call with this request id ended without an answer.
    AskUserClosed(String),
    ToolApproval(ToolApprovalInputRequest),
    /// Does the host grant the starting turn full access? A dropped sender means no.
    FullAccessCheck {
        request_id: String,
        response_tx: tokio::sync::oneshot::Sender<Option<bool>>,
    },
}

#[derive(Clone)]
pub struct ToolContext {
    pub session_id: String,
    pub message_id: String,
    pub tool_call_id: String,
    pub working_dir: Option<PathBuf>,
    /// Channel to the attached interactive client: stdin prompts and `ask_user`.
    pub stdin_request_tx: Option<tokio::sync::mpsc::UnboundedSender<ClientInputRequest>>,
    pub graceful_shutdown_signal: Option<InterruptSignal>,
    pub execution_mode: ToolExecutionMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExecutionMode {
    AgentTurn,
    Direct,
}

impl ToolContext {
    /// Child labels repeat across batches. Length-prefix the parent to make
    /// the identity unambiguous both at dispatch and when matching receipts.
    pub fn subcall_id(parent: &str, child: &str) -> String {
        format!("{}:{parent}:{child}", parent.len())
    }

    pub fn for_subcall(&self, tool_call_id: String) -> Self {
        Self {
            session_id: self.session_id.clone(),
            message_id: self.message_id.clone(),
            tool_call_id: Self::subcall_id(&self.tool_call_id, &tool_call_id),
            working_dir: self.working_dir.clone(),
            stdin_request_tx: self.stdin_request_tx.clone(),
            graceful_shutdown_signal: self.graceful_shutdown_signal.clone(),
            execution_mode: self.execution_mode,
        }
    }

    pub fn resolve_path(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else if let Some(ref base) = self.working_dir {
            base.join(path)
        } else {
            path.to_path_buf()
        }
    }
}

/// A tool that can be executed by the agent.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Tool name (must match what's sent to the API).
    fn name(&self) -> &str;

    /// Original MCP identity, independent of the provider-facing registry alias.
    fn mcp_identity(&self) -> Option<(&str, &str)> {
        None
    }

    /// Whether to advertise this tool to the model. Compatibility-only tools
    /// can remain executable without adding a redundant API definition.
    fn model_visible(&self) -> bool {
        true
    }

    /// Human-readable description.
    fn description(&self) -> &str;

    /// JSON Schema for the input parameters.
    fn parameters_schema(&self) -> Value;

    /// Execute the tool with the given input.
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput>;

    /// Convert to API tool definition.
    fn to_definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name().to_string(),
            description: self.description().to_string(),
            input_schema: ensure_intent_in_schema(self.parameters_schema()),
            defer_loading: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subcall_ids_are_parent_scoped_and_retry_stable() {
        let mut context = ToolContext {
            session_id: "same-session".into(),
            message_id: "same-message".into(),
            tool_call_id: "first-batch".into(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: ToolExecutionMode::AgentTurn,
        };
        let label = "batch-1-compile_remote".to_string();
        let first = context.for_subcall(label.clone());
        assert_eq!(
            first.tool_call_id,
            context.for_subcall(label.clone()).tool_call_id
        );
        assert_ne!(
            first.tool_call_id,
            context
                .for_subcall("batch-2-compile_remote".into())
                .tool_call_id
        );
        context.tool_call_id = "second-batch".into();
        let second = context.for_subcall(label);
        assert_ne!(first.tool_call_id, second.tool_call_id);
        assert_eq!(first.session_id, second.session_id);
        assert_eq!(first.message_id, second.message_id);
    }

    #[test]
    fn ensure_intent_adds_property_and_required() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": {"type": "string"}
            }
        });
        let out = ensure_intent_in_schema(schema);
        assert!(out["properties"]["intent"].is_object());
        let required: Vec<_> = out["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(required.contains(&"command"));
        assert!(required.contains(&"intent"));
    }

    #[test]
    fn ensure_intent_creates_required_array_when_missing() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {}
        });
        let out = ensure_intent_in_schema(schema);
        assert_eq!(out["required"], serde_json::json!(["intent"]));
    }

    #[test]
    fn ensure_intent_preserves_existing_intent_property() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["intent"],
            "properties": {
                "intent": {"type": "string", "description": "custom"}
            }
        });
        let out = ensure_intent_in_schema(schema);
        assert_eq!(out["properties"]["intent"]["description"], "custom");
        assert_eq!(
            out["required"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v.as_str() == Some("intent"))
                .count(),
            1
        );
    }

    #[test]
    fn ensure_intent_skips_non_object_schemas() {
        let schema = serde_json::json!({"type": "string"});
        let out = ensure_intent_in_schema(schema.clone());
        assert_eq!(out, schema);
    }
}

#[cfg(test)]
mod escape_hatch_tests {
    use super::*;

    #[test]
    fn never_adds_the_escape_hatch_to_a_schema() {
        // The flag would ride on every tool on every request. The refusal
        // message names it instead, and repeating the call also accepts.
        let mcp_shaped = serde_json::json!({
            "type": "object",
            "required": ["path"],
            "properties": { "path": { "type": "string" } }
        });
        let out = ensure_intent_in_schema(mcp_shaped);
        assert!(out["properties"].get(ACCEPT_LARGE_OUTPUT_KEY).is_none());
        assert_eq!(
            out["properties"]["intent"],
            serde_json::json!({"type": "string"})
        );
        let required: Vec<&str> = out["required"]
            .as_array()
            .expect("required array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(required.contains(&"intent"));
        assert!(!required.contains(&ACCEPT_LARGE_OUTPUT_KEY));
    }

    #[test]
    fn never_overwrites_a_schema_that_declares_the_flag_itself() {
        let custom = serde_json::json!({
            "type": "object",
            "properties": {
                ACCEPT_LARGE_OUTPUT_KEY: { "type": "boolean", "description": "custom" }
            }
        });
        let out = ensure_intent_in_schema(custom);
        assert_eq!(
            out["properties"][ACCEPT_LARGE_OUTPUT_KEY]["description"], "custom",
            "a tool's own declaration must survive injection"
        );
    }

    #[test]
    fn the_schema_key_matches_what_the_guard_reads() {
        // The registry reads this exact constant off raw tool input. If the two
        // ever diverge, the flag would be advertised but never honored, which is
        // worse than not offering it at all.
        assert_eq!(ACCEPT_LARGE_OUTPUT_KEY, "accept_large_output");
    }
}
