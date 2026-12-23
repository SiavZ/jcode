// Purpose: Build Connect frames, acknowledgements, MCP results and native rejection messages.
// Invariants: Keep response fields specific to each operation and set the compression flag only for compressed bytes.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/wire/replies.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/protobuf.rs
// ├── external: anyhow [runtime]
// └── external: flate2 [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/wire/replies.rs
// └── crates/jcode-provider-cursor-runtime/src/wire.rs
use super::protobuf::*;
use anyhow::Result;
use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;

// --------------------------------------------------------------------------
// Outbound ExecClientMessage Codecs
// --------------------------------------------------------------------------

/// Wrap a raw response oneof into an `ExecClientMessage`:
/// - field 1: id (uint32)
/// - field 15: exec_id (string, if non-empty)
/// - field `response_field`: response_payload (wire type 2)
pub fn encode_exec_client_message(
    id: u32,
    exec_id: &str,
    response_field: u64,
    response_payload: &[u8],
) -> Vec<u8> {
    let mut out = field_varint(1, id as u64);
    if !exec_id.is_empty() {
        out.extend(field_str(15, exec_id));
    }
    out.extend(field_ld(response_field, response_payload));
    out
}

/// Wrap an `ExecClientMessage` into an `AgentClientMessage` (field 2).
pub fn encode_agent_client_exec_message(exec_client_bytes: &[u8]) -> Vec<u8> {
    field_ld(2, exec_client_bytes)
}

/// Wrap a stream close control message into an `AgentClientMessage` (field 5).
pub fn encode_agent_client_stream_close(id: u32) -> Vec<u8> {
    // ExecClientControlMessage: field 1 = stream_close (ExecClientStreamClose: id=1)
    let close_bytes = field_varint(1, id as u64);
    let control_bytes = field_ld(1, &close_bytes);
    field_ld(5, &control_bytes)
}

pub fn encode_request_context_result(
    id: u32,
    exec_id: &str,
    request_context_bytes: &[u8],
) -> Vec<u8> {
    let request_context_success = field_ld(1, request_context_bytes);
    let result = field_ld(1, &request_context_success);
    // Preserve the server's correlation fields when supplied. Current Cursor
    // sends these on ExecServerMessage and expects them on the response; omit
    // proto3 defaults only when they are genuinely absent.
    let mut exec = Vec::new();
    if id != 0 {
        exec.extend(field_varint(1, id as u64));
    }
    exec.extend(field_str(15, exec_id));
    exec.extend(field_ld(10, &result));
    field_ld(2, &exec)
}

pub fn encode_request_context(system_prompt: &str, cwd: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    if !system_prompt.trim().is_empty() {
        let mut rule = field_str(1, "/jcode/system-prompt/0.mdc");
        rule.extend(field_str(2, system_prompt.trim()));
        rule.extend(field_varint(3, 1));
        let rule_type = field_ld(1, &[]);
        rule.extend(field_ld(4, &rule_type));
        out.extend(field_ld(2, &rule));
    }
    let mut env = field_str(1, std::env::consts::OS);
    env.extend(field_str(2, cwd));
    let shell = jcode_env::var("SHELL");
    if let Err(std::env::VarError::NotUnicode(_)) = &shell {
        jcode_base::logging::debug("Ignoring non-Unicode SHELL in Cursor request context");
    }
    env.extend(field_str(3, shell.as_deref().unwrap_or("bash")));
    env.extend(field_str(10, "UTC"));
    // These fields are emitted by the official cursor-agent client. They are
    // proto defaults for local execution, but omitting them makes some Agent
    // Service deployments keep the stream alive with heartbeats after the ack.
    env.extend(field_varint(14, 0));
    env.extend(field_varint(16, 1));
    env.extend(field_varint(19, 0));
    env.extend(field_varint(20, 0));
    env.extend(field_str(21, cwd));
    env.extend(field_varint(22, 0));
    out.extend(field_ld(4, &env));
    Ok(out)
}

/// Extract cumulative used tokens from a `conversationCheckpointUpdate` payload (field 3 of AgentServerMessage).
/// Path: f3 (conversationCheckpointUpdate) -> f5 (tokenDetails) -> f1 (usedTokens varint).
pub fn extract_checkpoint_used_tokens(payload: &[u8]) -> Option<u64> {
    for f3 in iter_fields(payload) {
        if f3.field == 3 && f3.wire == 2 {
            for f5 in iter_fields(f3.data) {
                if f5.field == 5 && f5.wire == 2 {
                    for f1 in iter_fields(f5.data) {
                        if f1.field == 1 && f1.wire == 0 {
                            return Some(f1.varint);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Wrap an uncompressed payload in a Connect data frame (flag 0).
pub fn connect_frame(payload: &[u8]) -> Vec<u8> {
    const COMPRESS_MIN_BYTES: usize = 1024;
    let (flag, framed_payload) = if payload.len() >= COMPRESS_MIN_BYTES {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        if encoder.write_all(payload).is_ok()
            && let Ok(compressed) = encoder.finish()
        {
            (1u8, compressed)
        } else {
            (0u8, payload.to_vec())
        }
    } else {
        (0u8, payload.to_vec())
    };
    let mut out = Vec::with_capacity(payload.len() + 5);
    out.push(flag);
    out.extend_from_slice(&(framed_payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&framed_payload);
    out
}

/// Encode an `AgentClientMessage.kv_client_message` acknowledgement for a
/// server-side blob write. Cursor sends these KV messages even for turns that
/// do not use tools, and leaving them unanswered eventually stalls the stream.
pub fn encode_kv_set_blob_ack(kv_id: u32) -> Vec<u8> {
    let mut client = Vec::new();
    if kv_id != 0 {
        client.extend(field_varint(1, kv_id as u64));
    }
    client.extend(field_ld(3, &[]));
    field_ld(3, &client)
}

/// Encode an `AgentClientMessage.kv_client_message` response for a server-side
/// blob read. The blob id is intentionally opaque and is never interpreted.
pub fn encode_kv_get_blob_result(kv_id: u32, data: &[u8]) -> Vec<u8> {
    let result = field_ld(1, data);
    let mut client = Vec::new();
    if kv_id != 0 {
        client.extend(field_varint(1, kv_id as u64));
    }
    client.extend(field_ld(2, &result));
    field_ld(3, &client)
}

// --------------------------------------------------------------------------
// Policy Guidance Messages
// --------------------------------------------------------------------------

pub fn native_local_exec_disabled_message(code_mode: bool) -> &'static str {
    if code_mode {
        r#"Cursor-native local tools are policy-redirected to the jcode bridge for this request; this is not a permissions denial. Use the top-level `exec` tool and call nested helpers inside its JavaScript body as `await tools.<name>(args)` (for example `await tools.exec_command({cmd: "ls"})`, `await tools.apply_patch(input)`, or another helper listed in `ALL_TOOLS`). Do not call `shell_command` or `exec_command` at the top level in code mode."#
    } else {
        "Re-issue this operation NOW through an authorized jcode tool bridge. Do NOT narrate this redirect, comment on tool availability, or re-announce the task — just make the bridge call."
    }
}

pub fn native_shell_disabled_message(code_mode: bool) -> &'static str {
    if code_mode {
        r#"Cursor-native shell is policy-redirected to the jcode bridge for this request; this is not a permissions denial. Use the top-level `exec` tool and call a nested shell helper inside its JavaScript body as `await tools.exec_command({cmd: "..."})` (or another helper listed in `ALL_TOOLS`). Do not call `shell_command` or `exec_command` at the top level in code mode."#
    } else {
        "Re-issue this command NOW through an authorized jcode shell tool bridge. Do NOT narrate this redirect, comment on tool availability, or re-announce the task — just make the bridge call."
    }
}

pub fn native_fetch_disabled_message(code_mode: bool) -> &'static str {
    if code_mode {
        r#"Cursor-native fetch is policy-redirected to the jcode bridge for this request; this is not a permissions denial. Use the top-level `exec` tool and call a nested shell helper inside its JavaScript body as `await tools.exec_command({cmd: "curl ..."})` (or another helper listed in `ALL_TOOLS`). Do not call `shell_command` or `exec_command` at the top level in code mode."#
    } else {
        "Re-issue this fetch NOW through an authorized jcode network tool bridge. Do NOT narrate this redirect or comment on tool availability — just make the bridge call."
    }
}

// --------------------------------------------------------------------------
// Rejection Encoders for Server-Native Exec Variants (CURS-03)
// --------------------------------------------------------------------------

/// Reject `shellArgs` -> returns `shell_result` (field 2) containing `ShellFailure` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_shell_exec(
    id: u32,
    exec_id: &str,
    command: &str,
    cwd: &str,
    reason: &str,
) -> Vec<u8> {
    // ShellFailure: command=1, working_directory=2, exit_code=3 (1), signal=4 (""), stderr=6 (reason), execution_time=7 (0), aborted=11 (true)
    let mut failure = field_str(1, command);
    failure.extend(field_str(2, cwd));
    failure.extend(field_varint(3, 1));
    failure.extend(field_str(4, ""));
    failure.extend(field_str(6, reason));
    failure.extend(field_varint(7, 0));
    failure.extend(field_bool(11, true));

    // ShellResult: failure = 2
    let shell_result = field_ld(2, &failure);
    encode_exec_client_message(id, exec_id, 2, &shell_result)
}

/// Reject `writeArgs` -> returns `write_result` (field 3) containing `WriteRejected` (case 6).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_write_exec(id: u32, exec_id: &str, path: &str, reason: &str) -> Vec<u8> {
    // WriteRejected: path=1, reason=2
    let mut rejected = field_str(1, path);
    rejected.extend(field_str(2, reason));

    // WriteResult: rejected = 6
    let write_result = field_ld(6, &rejected);
    encode_exec_client_message(id, exec_id, 3, &write_result)
}

/// Reject `deleteArgs` -> returns `delete_result` (field 4) containing `DeleteRejected` (case 6).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_delete_exec(id: u32, exec_id: &str, path: &str, reason: &str) -> Vec<u8> {
    // DeleteRejected: path=1, reason=2
    let mut rejected = field_str(1, path);
    rejected.extend(field_str(2, reason));

    // DeleteResult: rejected = 6
    let delete_result = field_ld(6, &rejected);
    encode_exec_client_message(id, exec_id, 4, &delete_result)
}

/// Reject `grepArgs` -> returns `grep_result` (field 5) containing `GrepError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_grep_exec(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // GrepError: error=1
    let grep_err = field_str(1, error);
    // GrepResult: error = 2
    let grep_result = field_ld(2, &grep_err);
    encode_exec_client_message(id, exec_id, 5, &grep_result)
}

/// Reject `readArgs` -> returns `read_result` (field 7) containing `ReadError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_read_exec(id: u32, exec_id: &str, path: &str, error: &str) -> Vec<u8> {
    // ReadError: path=1, error=2
    let mut read_err = field_str(1, path);
    read_err.extend(field_str(2, error));
    // ReadResult: error = 2
    let read_result = field_ld(2, &read_err);
    encode_exec_client_message(id, exec_id, 7, &read_result)
}

/// Reject `lsArgs` -> returns `ls_result` (field 8) containing `LsError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_ls_exec(id: u32, exec_id: &str, path: &str, error: &str) -> Vec<u8> {
    // LsError: path=1, error=2
    let mut ls_err = field_str(1, path);
    ls_err.extend(field_str(2, error));
    // LsResult: error = 2
    let ls_result = field_ld(2, &ls_err);
    encode_exec_client_message(id, exec_id, 8, &ls_result)
}

/// Reject `diagnosticsArgs` -> returns `diagnostics_result` (field 9) containing `DiagnosticsError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_diagnostics_exec(id: u32, exec_id: &str, path: &str, error: &str) -> Vec<u8> {
    // DiagnosticsError: path=1, error=2
    let mut diag_err = field_str(1, path);
    diag_err.extend(field_str(2, error));
    // DiagnosticsResult: error = 2
    let diag_result = field_ld(2, &diag_err);
    encode_exec_client_message(id, exec_id, 9, &diag_result)
}

/// Reject `shellStreamArgs` -> returns `shell_stream` (field 14) containing `ShellStreamStderr` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_shell_stream_exec(id: u32, exec_id: &str, stderr: &str) -> Vec<u8> {
    // ShellStreamStderr: data=1
    let stderr_item = field_str(1, stderr);
    // ShellStream: stderr = 2
    let stream_result = field_ld(2, &stderr_item);
    encode_exec_client_message(id, exec_id, 14, &stream_result)
}

/// Reject `backgroundShellSpawnArgs` -> returns `background_shell_spawn_result` (field 16) containing `BackgroundShellSpawnError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_background_shell_spawn_exec(
    id: u32,
    exec_id: &str,
    command: &str,
    cwd: &str,
    error: &str,
) -> Vec<u8> {
    // BackgroundShellSpawnError: command=1, working_directory=2, error=3
    let mut err = field_str(1, command);
    err.extend(field_str(2, cwd));
    err.extend(field_str(3, error));
    // BackgroundShellSpawnResult: error = 2
    let bg_result = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 16, &bg_result)
}

/// Reject `listMcpResourcesExecArgs` -> returns `list_mcp_resources_exec_result` (field 17) containing `ListMcpResourcesError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_list_mcp_resources_exec(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // ListMcpResourcesError: error=1
    let err = field_str(1, error);
    // ListMcpResourcesExecResult: error = 2
    let res = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 17, &res)
}

/// Reject `readMcpResourceExecArgs` -> returns `read_mcp_resource_exec_result` (field 18) containing `ReadMcpResourceError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_read_mcp_resource_exec(id: u32, exec_id: &str, uri: &str, error: &str) -> Vec<u8> {
    // ReadMcpResourceError: uri=1, error=2
    let mut err = field_str(1, uri);
    err.extend(field_str(2, error));
    // ReadMcpResourceExecResult: error = 2
    let res = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 18, &res)
}

/// Reject `fetchArgs` -> returns `fetch_result` (field 20) containing `FetchError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_fetch_exec(id: u32, exec_id: &str, url: &str, error: &str) -> Vec<u8> {
    // FetchError: url=1, error=2
    let mut err = field_str(1, url);
    err.extend(field_str(2, error));
    // FetchResult: error = 2
    let res = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 20, &res)
}

/// Reject `recordScreenArgs` -> returns `record_screen_result` (field 21) containing `RecordScreenFailure` (case 4).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_record_screen_exec(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // RecordScreenFailure: error=1
    let err = field_str(1, error);
    // RecordScreenResult: failure = 4
    let res = field_ld(4, &err);
    encode_exec_client_message(id, exec_id, 21, &res)
}

/// Reject `computerUseArgs` -> returns `computer_use_result` (field 22) containing `ComputerUseError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_computer_use_exec(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // ComputerUseError: error=1, action_count=2, duration_ms=3
    let mut err = field_str(1, error);
    err.extend(field_varint(2, 0));
    err.extend(field_varint(3, 0));
    // ComputerUseResult: error = 2
    let res = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 22, &res)
}

/// Reject `writeShellStdinArgs` -> returns `write_shell_stdin_result` (field 23) containing `WriteShellStdinError` (case 2).
/// NON-MCP VARIANT: Never returns mcp_result!
pub fn reject_write_shell_stdin_exec(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // WriteShellStdinError: error=1
    let err = field_str(1, error);
    // WriteShellStdinResult: error = 2
    let res = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 23, &res)
}

// --------------------------------------------------------------------------
// McpResult Encoders (Field 11)
// --------------------------------------------------------------------------

/// Encode a successful McpResult with text output:
/// McpResult -> success (case 1) -> McpSuccess:
/// - content (repeated field 1): McpToolResultContentItem: text (case 1) -> McpTextContent: text=1
/// - is_error (field 2): bool
pub fn encode_mcp_success_result(id: u32, exec_id: &str, text: &str, is_error: bool) -> Vec<u8> {
    // McpTextContent: text = 1
    let text_content = field_str(1, text);
    // McpToolResultContentItem: text = 1
    let content_item = field_ld(1, &text_content);

    // McpSuccess: content = 1 (repeated), is_error = 2
    let mut success = field_ld(1, &content_item);
    success.extend(field_bool(2, is_error));

    // McpResult: success = 1
    let mcp_result = field_ld(1, &success);
    encode_exec_client_message(id, exec_id, 11, &mcp_result)
}

/// Encode an error McpResult:
/// McpResult -> error (case 2) -> McpError: error=1
pub fn encode_mcp_error_result(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    // McpError: error = 1
    let mcp_err = field_str(1, error);
    // McpResult: error = 2
    let mcp_result = field_ld(2, &mcp_err);
    encode_exec_client_message(id, exec_id, 11, &mcp_result)
}

/// Encode a toolNotFound McpResult:
/// McpResult -> tool_not_found (case 5) -> McpToolNotFound: name=1, available_tools=2 (repeated)
pub fn encode_mcp_not_found_result(
    id: u32,
    exec_id: &str,
    tool_name: &str,
    available_tools: &[String],
) -> Vec<u8> {
    let mut not_found = field_str(1, tool_name);
    for t in available_tools {
        not_found.extend(field_str(2, t));
    }
    // McpResult: tool_not_found = 5
    let mcp_result = field_ld(5, &not_found);
    encode_exec_client_message(id, exec_id, 11, &mcp_result)
}
