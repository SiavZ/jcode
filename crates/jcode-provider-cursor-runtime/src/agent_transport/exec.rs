// Purpose: Answer agent execution requests and return MCP calls to the turn loop.
// Invariants: Preserve both correlation IDs, frame context replies once and reject native execution through its matching variant.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/endpoint.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// └── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
use super::endpoint::stream_debug;
use tokio::sync::mpsc;

pub(crate) fn parse_tool_request_id(request_id: &str) -> (u32, &str) {
    let mut parts = request_id.splitn(3, ':');
    let _stream_uuid = parts.next();
    let id = parts.next().map_or(1, |part| {
        part.parse::<u32>().unwrap_or_else(|err| {
            stream_debug(format_args!("invalid tool request number ({err}), using 1"));
            1
        })
    });
    (id, parts.next().unwrap_or(""))
}

pub(crate) fn resolve_native_tool_name(
    advertised_name: &str,
    auxiliary_name: &str,
    tools: &[jcode_message_types::ToolDefinition],
) -> String {
    let candidates = [auxiliary_name, advertised_name];
    let aliases = crate::wire::mcp_wire_aliases(tools);
    for tool in tools {
        let wire_name = aliases.get(&tool.name).map(String::as_str).unwrap_or("");
        let safe_bare_name = crate::wire::mcp_bare_name(wire_name);
        if candidates.iter().any(|candidate| {
            !candidate.is_empty()
                && (*candidate == tool.name
                    || *candidate == wire_name
                    || *candidate == safe_bare_name)
        }) {
            return tool.name.clone();
        }
    }

    if auxiliary_name.is_empty() {
        crate::wire::mcp_bare_name(advertised_name).to_string()
    } else {
        auxiliary_name.to_string()
    }
}

pub(super) async fn handle_exec(
    msg: crate::wire::ExecServerMessage,
    tools: &[jcode_message_types::ToolDefinition],
    outbound_tx: &mpsc::Sender<Vec<u8>>,
) -> Option<(u32, String, crate::wire::McpArgs)> {
    use crate::wire::ExecServerMessageVariant;
    let reply = match msg.variant {
        ExecServerMessageVariant::Mcp(args) => return Some((msg.id, msg.exec_id, args)),
        ExecServerMessageVariant::RequestContext(_) => {
            // The current AgentService request-context ack is intentionally
            // empty. Tool definitions already travel in RunRequest.mcp_tools;
            // echoing them here double-advertises the tools and can leave the
            // server at HTTP 200 with no response frames.
            // `encode_request_context_result` already returns
            // the AgentClientMessage wrapper (field 2). Do not
            // wrap it a second time, or AgentService keeps the
            // stream open and emits only heartbeats.
            crate::wire::encode_request_context_result(msg.id, &msg.exec_id, &[])
        }
        ExecServerMessageVariant::Shell(args) => {
            let rej = crate::wire::reject_shell_exec(
                msg.id,
                &msg.exec_id,
                &args.command,
                &args.working_directory,
                crate::wire::native_shell_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Write(args) => {
            let rej = crate::wire::reject_write_exec(
                msg.id,
                &msg.exec_id,
                &args.path,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Delete(args) => {
            let rej = crate::wire::reject_delete_exec(
                msg.id,
                &msg.exec_id,
                &args.path,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Grep(_) => {
            let rej = crate::wire::reject_grep_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Read(args) => {
            let rej = crate::wire::reject_read_exec(
                msg.id,
                &msg.exec_id,
                &args.path,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Ls(args) => {
            let rej = crate::wire::reject_ls_exec(
                msg.id,
                &msg.exec_id,
                &args.path,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Diagnostics(args) => {
            let rej = crate::wire::reject_diagnostics_exec(
                msg.id,
                &msg.exec_id,
                &args.path,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::ShellStream(_) => {
            let rej = crate::wire::reject_shell_stream_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_shell_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::BackgroundShellSpawn(args) => {
            let rej = crate::wire::reject_background_shell_spawn_exec(
                msg.id,
                &msg.exec_id,
                &args.command,
                &args.working_directory,
                crate::wire::native_shell_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::ListMcpResources(_) => {
            let rej = crate::wire::reject_list_mcp_resources_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::ReadMcpResource(args) => {
            let rej = crate::wire::reject_read_mcp_resource_exec(
                msg.id,
                &msg.exec_id,
                &args.uri,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::Fetch(args) => {
            let rej = crate::wire::reject_fetch_exec(
                msg.id,
                &msg.exec_id,
                &args.url,
                crate::wire::native_fetch_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::RecordScreen(_) => {
            let rej = crate::wire::reject_record_screen_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::ComputerUse(_) => {
            let rej = crate::wire::reject_computer_use_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_local_exec_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::WriteShellStdin(_) => {
            let rej = crate::wire::reject_write_shell_stdin_exec(
                msg.id,
                &msg.exec_id,
                crate::wire::native_shell_disabled_message(false),
            );
            crate::wire::encode_agent_client_exec_message(&rej)
        }
        ExecServerMessageVariant::McpState(args) => {
            stream_debug(format_args!(
                "mcp_state requested servers={:?} kick_only={}",
                args.server_identifiers, args.kick_only
            ));
            let res = crate::wire::encode_mcp_state_result(msg.id, &msg.exec_id, &args, tools)
                .unwrap_or_else(|error| {
                    crate::wire::encode_mcp_state_error(
                        msg.id,
                        &msg.exec_id,
                        &format!("jcode could not describe its tools: {error}"),
                    )
                });
            crate::wire::encode_agent_client_exec_message(&res)
        }
        ExecServerMessageVariant::McpAllowlistPrecheck {
            provider_identifier,
        } => {
            let allowlisted = provider_identifier == crate::wire::JCODE_TOOL_PROVIDER;
            stream_debug(format_args!(
                "mcp allowlist precheck provider={provider_identifier} allowlisted={allowlisted}"
            ));
            let res = crate::wire::encode_allowlist_precheck_result(
                msg.id,
                &msg.exec_id,
                42,
                allowlisted,
            );
            crate::wire::encode_agent_client_exec_message(&res)
        }
        ExecServerMessageVariant::OtherAllowlistPrecheck(field) => {
            stream_debug(format_args!("allowlist precheck field={field} denied"));
            let res =
                crate::wire::encode_allowlist_precheck_result(msg.id, &msg.exec_id, field, false);
            crate::wire::encode_agent_client_exec_message(&res)
        }
        ExecServerMessageVariant::Unknown(field, _) => {
            // An unanswered exec request stalls AgentService with
            // heartbeat-only frames. Make that visible instead of
            // silently waiting out the idle timeout.
            jcode_base::logging::warn(&format!(
                "Cursor agent sent unsupported exec request field {field}; the turn may stall"
            ));
            stream_debug(format_args!("unsupported exec field={field}"));
            return None;
        }
    };
    if outbound_tx
        .send(crate::wire::connect_frame(&reply))
        .await
        .is_err()
    {
        jcode_base::logging::warn("Cursor exec reply could not be sent: request stream closed");
    }
    None
}
