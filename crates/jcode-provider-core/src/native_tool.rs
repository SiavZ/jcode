// Purpose: Package host-executed tool successes, failures and images for provider bridges.
// Invariants: Images stay in process and the serialized result contains the request ID, error flag and text payload only.
// Outbound module/file tree:
// crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// └── crates/jcode-tui/src/tui/app/turn_recovery_tests/tool_receipts.rs
use jcode_tool_types::{ToolImage, ToolOutput};
use serde::Serialize;

/// Channel for sending provider-native tool results back to a provider bridge.
pub type NativeToolResultSender = tokio::sync::mpsc::Sender<NativeToolResult>;

/// Claude streams the visible tool use and its receipt separately from the MCP callback.
pub const CLAUDE_MCP_REQUEST_PREFIX: &str = "claude-mcp:";

/// Approvals and questions refer to the visible tool, replies to the callback.
pub fn native_tool_call_id(request_id: &str) -> &str {
    request_id
        .strip_prefix(CLAUDE_MCP_REQUEST_PREFIX)
        .unwrap_or(request_id)
}

/// Native tool result to send back to provider bridges that delegate tool execution to jcode.
#[derive(Debug, Clone, Serialize)]
pub struct NativeToolResult {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub request_id: String,
    pub result: NativeToolResultPayload,
    pub is_error: bool,
    /// In-process attachments; provider bridges encode their own image blocks.
    #[serde(skip)]
    pub images: Vec<ToolImage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeToolResultPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl NativeToolResult {
    pub fn success(request_id: String, output: String) -> Self {
        Self {
            msg_type: "native_tool_result",
            request_id,
            result: NativeToolResultPayload {
                output: Some(output),
                error: None,
            },
            is_error: false,
            images: Vec::new(),
        }
    }

    pub fn from_tool_output(request_id: String, output: ToolOutput) -> Self {
        let mut result = Self::success(request_id, output.output);
        result.images = output.images;
        result
    }

    pub fn error(request_id: String, error: String) -> Self {
        Self {
            msg_type: "native_tool_result",
            request_id,
            result: NativeToolResultPayload {
                output: None,
                error: Some(error),
            },
            is_error: true,
            images: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn images_preserve_the_generic_native_wire_shape() {
        let output = ToolOutput::new("captured").with_image("image/png", "cG5n");
        let result = NativeToolResult::from_tool_output("request".into(), output);
        assert_eq!(result.images.len(), 1);
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({"type":"native_tool_result", "request_id":"request",
                "result":{"output":"captured"}, "is_error":false})
        );
    }
}
