// Purpose: Expose wire codecs and construct collision-safe tool advertisements and state replies.
// Invariants: Keep the bridge namespace stable and use the same bounded aliases for eager and requested descriptors.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/inbound.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/protobuf.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/replies.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/blobs.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/request.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/execution.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/mcp.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
//! Low-level protobuf wire codecs, bounded google.protobuf.Value encoders/decoders,
//! tool schema serialization, and server-native execution rejection encoders for Cursor.
//!
//! Conforms to OpenCodex `agent_pb.ts` and `native-exec.ts` specifications.

mod inbound;
mod protobuf;
mod replies;
pub use inbound::*;
pub use protobuf::*;
pub use replies::*;

use anyhow::{Context, Result};
use jcode_message_types::ToolDefinition;
use std::collections::{HashMap, HashSet};

/// Cursor's AgentService rejects MCP names that collide with its builtins.
/// `cc_` is the namespace used by the proven public bridge implementation.
pub const JCODE_TOOL_PROVIDER: &str = "ccbridge";
pub const JCODE_TOOL_PREFIX: &str = "cc_";
pub const MAX_CURSOR_TOOL_NAME_LEN: usize = 128;

// --------------------------------------------------------------------------
// McpToolDefinition & McpTools
// --------------------------------------------------------------------------

/// Derive the `cc_` namespaced wire name used by Cursor's AgentService.
pub fn mcp_wire_name(tool_name: &str) -> String {
    let bare = tool_name
        .strip_prefix(JCODE_TOOL_PREFIX)
        .unwrap_or(tool_name);
    let mut sanitized = String::with_capacity(bare.len() + JCODE_TOOL_PREFIX.len());
    sanitized.push_str(JCODE_TOOL_PREFIX);
    sanitized.push_str(&sanitize_cursor_name(bare));
    fit_cursor_name(&sanitized, tool_name)
}

/// Normalize a name at the final Cursor protocol boundary.
///
/// Cursor validates every name-bearing field with `^[a-zA-Z0-9_-]+$`. Keep
/// this helper independent from MCP alias allocation so every encoder path can
/// defensively apply the same contract, including secondary name fields.
fn sanitize_cursor_name(name: &str) -> String {
    let mut sanitized = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            sanitized.push(ch);
        } else {
            sanitized.push('_');
        }
    }
    if sanitized.is_empty() {
        sanitized.push_str("tool");
    }
    sanitized
}

/// Build a deterministic, reversible mapping from local registry names to
/// Cursor-safe names. Normalization is intentionally lossy, so collisions are
/// resolved with a stable hash instead of silently dispatching the wrong tool.
pub fn mcp_wire_aliases(tools: &[ToolDefinition]) -> HashMap<String, String> {
    let mut names = tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();

    let mut aliases = HashMap::with_capacity(names.len());
    let mut used = HashSet::with_capacity(names.len());
    for name in names {
        let base = mcp_wire_name(&name);
        let alias = if used.insert(base.clone()) {
            base
        } else {
            let hash = stable_name_hash(&name);
            let mut candidate = fit_cursor_name(&base, &name);
            let suffix = format!("__{hash:08x}");
            let prefix_len = MAX_CURSOR_TOOL_NAME_LEN.saturating_sub(suffix.len());
            candidate.truncate(prefix_len);
            candidate.push_str(&suffix);
            let mut counter = 2u32;
            while !used.insert(candidate.clone()) {
                let numbered = format!("{suffix}_{counter}");
                let prefix_len = MAX_CURSOR_TOOL_NAME_LEN.saturating_sub(numbered.len());
                candidate = base.chars().take(prefix_len).collect();
                candidate.push_str(&numbered);
                counter = counter.saturating_add(1);
            }
            candidate
        };
        aliases.insert(name, alias);
    }
    aliases
}

fn fit_cursor_name(name: &str, original: &str) -> String {
    if name.len() <= MAX_CURSOR_TOOL_NAME_LEN {
        return name.to_string();
    }
    let suffix = format!("__{:08x}", stable_name_hash(original));
    let prefix_len = MAX_CURSOR_TOOL_NAME_LEN.saturating_sub(suffix.len());
    let mut fitted = name.chars().take(prefix_len).collect::<String>();
    fitted.push_str(&suffix);
    fitted
}

fn stable_name_hash(value: &str) -> u32 {
    let mut hash = 0x811c9dc5u32;
    for byte in value.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x01000193);
    }
    hash
}

/// Extract bare tool name from an advertised or inbound wire name.
pub fn mcp_bare_name(wire_name: &str) -> &str {
    if let Some(rest) = wire_name.strip_prefix(JCODE_TOOL_PREFIX) {
        rest
    } else if let Some((_, rest)) = wire_name.split_once("__") {
        rest
    } else {
        wire_name
    }
}

/// Encode an `McpToolDefinition` message:
/// - field 1: name (string)
/// - field 2: description (string)
/// - field 3: input_schema (bytes, serialized google.protobuf.Value)
/// - field 4: provider_identifier (string, `ccbridge`)
/// - field 5: tool_name (string, bare/safe name)
pub fn encode_mcp_tool_definition(def: &ToolDefinition) -> Result<Vec<u8>> {
    let wire_name = mcp_wire_name(&def.name);
    encode_mcp_tool_definition_with_wire_name(def, &wire_name)
}

fn encode_mcp_tool_definition_with_wire_name(
    def: &ToolDefinition,
    wire_name: &str,
) -> Result<Vec<u8>> {
    // Cursor validates both name-bearing fields even though the public bridge
    // calls field 5 `tool_name`. Use the same safe spelling for both fields.
    // The runtime resolves this alias back to the original registry key when a
    // call returns, so sanitizing cannot break local MCP dispatch.
    let safe_wire_name = fit_cursor_name(&sanitize_cursor_name(wire_name), wire_name);
    let safe_tool_name = fit_cursor_name(
        &sanitize_cursor_name(mcp_bare_name(wire_name)),
        mcp_bare_name(wire_name),
    );
    let schema_bytes = encode_google_protobuf_value(&def.input_schema, 0)
        .context("Failed to encode tool input_schema to google.protobuf.Value")?;

    let mut out = field_str(1, &safe_wire_name);
    out.extend(field_str(2, &def.description));
    out.extend(field_ld(3, &schema_bytes));
    out.extend(field_str(4, JCODE_TOOL_PROVIDER));
    out.extend(field_str(5, &safe_tool_name));
    Ok(out)
}

/// Encode an `McpTools` message containing repeated `mcp_tools` (field 1).
pub fn encode_mcp_tools(tools: &[ToolDefinition]) -> Result<Vec<u8>> {
    let aliases = mcp_wire_aliases(tools);
    let mut out = Vec::new();
    for tool in tools {
        let wire_name = aliases
            .get(&tool.name)
            .cloned()
            .unwrap_or_else(|| mcp_wire_name(&tool.name));
        let def_bytes = encode_mcp_tool_definition_with_wire_name(tool, &wire_name)?;
        out.extend(field_ld(1, &def_bytes));
    }
    Ok(out)
}

/// Encode an `ExecClientMessage` answering `McpStateExecArgs` with
/// `mcp_state_exec_result` (field 36) -> `McpStateSuccess` (case 1).
///
/// jcode advertises every bridged tool under one pseudo server,
/// [`JCODE_TOOL_PROVIDER`]. Report that server as ready with the same tool
/// definitions sent in `RunRequest.mcp_tools` so Cursor proceeds to the
/// `McpArgs` call instead of waiting for a server it thinks is still loading.
pub fn encode_mcp_state_result(
    id: u32,
    exec_id: &str,
    requested: &McpStateExecArgs,
    tools: &[ToolDefinition],
) -> Result<Vec<u8>> {
    let mut success = Vec::new();
    let wants_bridge = requested.server_identifiers.is_empty()
        || requested
            .server_identifiers
            .iter()
            .any(|id| id == JCODE_TOOL_PROVIDER);
    if wants_bridge {
        // McpStateServer: server_name=1, server_identifier=2, tools=5 (repeated
        // McpToolDefinition), status=7
        let mut server = field_str(1, JCODE_TOOL_PROVIDER);
        server.extend(field_str(2, JCODE_TOOL_PROVIDER));
        let aliases = mcp_wire_aliases(tools);
        for tool in tools {
            let wire_name = aliases
                .get(&tool.name)
                .cloned()
                .unwrap_or_else(|| mcp_wire_name(&tool.name));
            let def = encode_mcp_tool_definition_with_wire_name(tool, &wire_name)?;
            server.extend(field_ld(5, &def));
        }
        server.extend(field_str(7, "ready"));
        // McpStateSuccess: servers=1 (repeated)
        success.extend(field_ld(1, &server));
    }
    // McpStateExecResult: success = 1
    let result = field_ld(1, &success);
    Ok(encode_exec_client_message(id, exec_id, 36, &result))
}

/// Encode an `McpStateError` result (case 2) for `McpStateExecArgs`.
pub fn encode_mcp_state_error(id: u32, exec_id: &str, error: &str) -> Vec<u8> {
    let err = field_str(1, error);
    let result = field_ld(2, &err);
    encode_exec_client_message(id, exec_id, 36, &result)
}

/// Answer an allowlist precheck (`*AllowlistPrecheckResult { allowlisted = 1 }`)
/// on `response_field` (41 shell, 42 mcp, 43 web fetch). jcode applies its own
/// permission policy when it executes a bridged tool, so its `ccbridge` MCP
/// tools are pre-approved. Cursor's native shell/fetch are not (jcode rejects
/// those exec requests anyway). Leaving a precheck unanswered stalls the turn.
pub fn encode_allowlist_precheck_result(
    id: u32,
    exec_id: &str,
    response_field: u64,
    allowlisted: bool,
) -> Vec<u8> {
    let result = field_bool(1, allowlisted);
    encode_exec_client_message(id, exec_id, response_field, &result)
}
