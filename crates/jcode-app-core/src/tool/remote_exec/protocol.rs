// Purpose: Define the newline-delimited JSON frames, worker environment snapshot and remote hook outcome exchanged with execution workers.
// Invariants: Frames are tagged by snake_case type and optional result fields default when absent.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Environment snapshot reported by an execution worker via `ProbeEnv`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerEnvInfo {
    pub os: String,
    pub arch: String,
    pub hostname: Option<String>,
    pub working_dir: Option<PathBuf>,
    pub git_branch: Option<String>,
}

/// Outcome of a shell hook executed inside the remote execution environment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteHookOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Frame {
    Call {
        id: u64,
        name: String,
        input: Value,
        session_id: String,
        message_id: String,
        tool_call_id: String,
        working_dir: Option<PathBuf>,
        #[serde(default)]
        outer_handoff: bool,
    },
    Infer {
        id: u64,
        binding: String,
        messages: Vec<crate::message::Message>,
        tools: Vec<crate::message::ToolDefinition>,
        system: String,
        /// The worker acknowledges support by using InferCallback, never a
        /// generic event that a legacy runtime might execute without a reply.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        callback_v1: Option<super::inference::Mode>,
    },
    InferCallback {
        id: u64,
        request_id: String,
        tool_name: String,
        input: Value,
    },
    InferReceipt {
        id: u64,
        request_id: String,
        content: String,
        is_error: bool,
    },
    InferEvent {
        id: u64,
        event: Box<crate::message::StreamEvent>,
        /// Token counter layout only, never an account, provider or price.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_includes_cache: Option<bool>,
    },
    InferEnd {
        id: u64,
        error: Option<String>,
    },
    Cancel {
        id: u64,
    },
    HandoffRequest {
        id: u64,
    },
    ProbeEnv {
        id: u64,
        working_dir: Option<PathBuf>,
    },
    EnvInfo {
        id: u64,
        info: WorkerEnvInfo,
    },
    RunHook {
        id: u64,
        command: String,
        #[serde(default)]
        stdin_json: String,
        working_dir: Option<PathBuf>,
        timeout_ms: u64,
    },
    HookResult {
        id: u64,
        outcome: RemoteHookOutcome,
    },
    OutputChunk {
        id: u64,
        stream: String,
        data: String,
    },
    Result {
        id: u64,
        #[serde(default)]
        output: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        metadata: Option<Value>,
        #[serde(default)]
        images: Vec<WireImage>,
        #[serde(default)]
        error: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct WireImage {
    pub(super) media_type: String,
    pub(super) data: String,
    #[serde(default)]
    pub(super) label: Option<String>,
}
