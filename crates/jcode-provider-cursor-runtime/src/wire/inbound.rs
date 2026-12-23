// Purpose: Decode protobuf execution requests into typed arguments and correlation fields.
// Invariants: Require a oneof payload and retain unknown variants and MCP precheck response numbers.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/wire/inbound.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/protobuf.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/wire/inbound.rs
// └── crates/jcode-provider-cursor-runtime/src/wire.rs
use super::protobuf::{checked_fields, decode_cursor_args_map, iter_fields};
use anyhow::{Context, Result, bail};
use serde_json::Value;

// --------------------------------------------------------------------------
// Inbound ExecServerMessage Types & Decoder
// --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ShellArgs {
    pub command: String,
    pub working_directory: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WriteArgs {
    pub path: String,
    pub file_text: String,
    pub file_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeleteArgs {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GrepArgs {
    pub pattern: String,
    pub path: String,
    pub case_insensitive: bool,
    pub glob: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadArgs {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LsArgs {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticsArgs {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestContextArgs {}

#[derive(Debug, Clone, PartialEq)]
pub struct McpArgs {
    pub name: String,
    pub args: Value,
    pub tool_call_id: String,
    pub provider_identifier: String,
    pub tool_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShellStreamArgs {
    pub command: String,
    pub working_directory: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundShellSpawnArgs {
    pub command: String,
    pub working_directory: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListMcpResourcesExecArgs {}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadMcpResourceExecArgs {
    pub server: String,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FetchArgs {
    pub url: String,
    pub tool_call_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordScreenArgs {}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputerUseArgs {}

#[derive(Debug, Clone, PartialEq)]
pub struct WriteShellStdinArgs {
    pub shell_id: u32,
    pub stdin: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExecServerMessageVariant {
    Shell(ShellArgs),
    Write(WriteArgs),
    Delete(DeleteArgs),
    Grep(GrepArgs),
    Read(ReadArgs),
    Ls(LsArgs),
    Diagnostics(DiagnosticsArgs),
    RequestContext(RequestContextArgs),
    Mcp(McpArgs),
    ShellStream(ShellStreamArgs),
    BackgroundShellSpawn(BackgroundShellSpawnArgs),
    ListMcpResources(ListMcpResourcesExecArgs),
    ReadMcpResource(ReadMcpResourceExecArgs),
    Fetch(FetchArgs),
    RecordScreen(RecordScreenArgs),
    ComputerUse(ComputerUseArgs),
    WriteShellStdin(WriteShellStdinArgs),
    McpState(McpStateExecArgs),
    /// `mcp_allowlist_precheck_args` (42): provider_identifier=1, tool_name=2.
    McpAllowlistPrecheck {
        provider_identifier: String,
    },
    /// `shell_allowlist_precheck_args` (41) / `web_fetch_allowlist_precheck_args`
    /// (43). Carries the ExecClientMessage response field number.
    OtherAllowlistPrecheck(u64),
    Unknown(u64, Vec<u8>),
}

/// `McpStateExecArgs` (ExecServerMessage field 36). Cursor asks for the state
/// of the listed MCP servers before it dispatches an `McpArgs` call. Leaving
/// it unanswered stalls the turn with only heartbeat frames.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpStateExecArgs {
    pub server_identifiers: Vec<String>,
    pub kick_only: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecServerMessage {
    pub id: u32,
    pub exec_id: String,
    pub variant: ExecServerMessageVariant,
}

/// Decode an `ExecServerMessage` from protobuf wire bytes.
pub fn decode_exec_server_message(bytes: &[u8]) -> Result<ExecServerMessage> {
    let mut id = None;
    let mut exec_id = None;
    let mut variant = None;

    for field in checked_fields(bytes)? {
        if !matches!(field.field, 1 | 15 | 19) && variant.is_some() {
            bail!("Ambiguous Cursor execution request");
        }
        match field.field {
            1 if field.wire == 0 && id.is_none() => id = Some(u32::try_from(field.varint)?),
            15 if field.wire == 2 && exec_id.is_none() => {
                exec_id = Some(std::str::from_utf8(field.data)?.to_string());
            }
            1 | 15 => bail!("Invalid or duplicate Cursor execution ID"),
            19 => {
                // span_context: tracing metadata, ignored
            }
            2 => {
                // ShellArgs (command=1, working_directory=2)
                let mut cmd = String::new();
                let mut cwd = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cmd = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cwd = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Shell(ShellArgs {
                    command: cmd,
                    working_directory: cwd,
                }));
            }
            3 => {
                // WriteArgs (path=1, file_text=2, file_bytes=3)
                let mut path = String::new();
                let mut file_text = String::new();
                let mut file_bytes = Vec::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        file_text = s.to_string();
                    } else if f.field == 3 {
                        file_bytes = f.data.to_vec();
                    }
                }
                variant = Some(ExecServerMessageVariant::Write(WriteArgs {
                    path,
                    file_text,
                    file_bytes,
                }));
            }
            4 => {
                // DeleteArgs (path=1)
                let mut path = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Delete(DeleteArgs { path }));
            }
            5 => {
                // GrepArgs (pattern=1, path=2, case_insensitive=3, glob=4)
                let mut pattern = String::new();
                let mut path = String::new();
                let mut case_insensitive = false;
                let mut glob = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        pattern = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    } else if f.field == 3 {
                        case_insensitive = f.varint != 0;
                    } else if f.field == 4
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        glob = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Grep(GrepArgs {
                    pattern,
                    path,
                    case_insensitive,
                    glob,
                }));
            }
            7 => {
                // ReadArgs (path=1)
                let mut path = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Read(ReadArgs { path }));
            }
            8 => {
                // LsArgs (path=1)
                let mut path = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Ls(LsArgs { path }));
            }
            9 => {
                // DiagnosticsArgs (path=1)
                let mut path = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        path = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Diagnostics(DiagnosticsArgs {
                    path,
                }));
            }
            10 => {
                variant = Some(ExecServerMessageVariant::RequestContext(
                    RequestContextArgs {},
                ));
            }
            11 => {
                // McpArgs (name=1, args=2 map, tool_call_id=3, provider_identifier=4, tool_name=5)
                anyhow::ensure!(field.wire == 2, "Invalid Cursor MCP request");
                let args = decode_cursor_args_map(field.data)?;
                let string = |number| -> Result<String> {
                    let mut fields = iter_fields(field.data).filter(|f| f.field == number);
                    let Some(value) = fields.next() else {
                        return Ok(String::new());
                    };
                    anyhow::ensure!(
                        value.wire == 2 && fields.next().is_none(),
                        "Invalid or duplicate MCP field {number}"
                    );
                    Ok(std::str::from_utf8(value.data)?.to_string())
                };
                variant = Some(ExecServerMessageVariant::Mcp(McpArgs {
                    name: string(1)?,
                    args,
                    tool_call_id: string(3)?,
                    provider_identifier: string(4)?,
                    tool_name: string(5)?,
                }));
            }
            14 => {
                let mut cmd = String::new();
                let mut cwd = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cmd = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cwd = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::ShellStream(ShellStreamArgs {
                    command: cmd,
                    working_directory: cwd,
                }));
            }
            16 => {
                let mut cmd = String::new();
                let mut cwd = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cmd = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        cwd = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::BackgroundShellSpawn(
                    BackgroundShellSpawnArgs {
                        command: cmd,
                        working_directory: cwd,
                    },
                ));
            }
            17 => {
                variant = Some(ExecServerMessageVariant::ListMcpResources(
                    ListMcpResourcesExecArgs {},
                ));
            }
            18 => {
                let mut server = String::new();
                let mut uri = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        server = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        uri = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::ReadMcpResource(
                    ReadMcpResourceExecArgs { server, uri },
                ));
            }
            20 => {
                let mut url = String::new();
                let mut tool_call_id = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        url = s.to_string();
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        tool_call_id = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::Fetch(FetchArgs {
                    url,
                    tool_call_id,
                }));
            }
            21 => variant = Some(ExecServerMessageVariant::RecordScreen(RecordScreenArgs {})),
            22 => variant = Some(ExecServerMessageVariant::ComputerUse(ComputerUseArgs {})),
            23 => {
                let mut shell_id = 0u32;
                let mut stdin = String::new();
                for f in iter_fields(field.data) {
                    if f.field == 1 {
                        shell_id = f.varint as u32;
                    } else if f.field == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        stdin = s.to_string();
                    }
                }
                variant = Some(ExecServerMessageVariant::WriteShellStdin(
                    WriteShellStdinArgs { shell_id, stdin },
                ));
            }
            36 => {
                // McpStateExecArgs (server_identifiers=1 repeated, kick_only=2)
                let mut args = McpStateExecArgs::default();
                for f in iter_fields(field.data) {
                    if f.field == 1
                        && f.wire == 2
                        && let Ok(s) = std::str::from_utf8(f.data)
                    {
                        args.server_identifiers.push(s.to_string());
                    } else if f.field == 2 && f.wire == 0 {
                        args.kick_only = f.varint != 0;
                    }
                }
                variant = Some(ExecServerMessageVariant::McpState(args));
            }
            42 => {
                let provider_identifier = iter_fields(field.data)
                    .find(|f| f.field == 1 && f.wire == 2)
                    .map_or("", |f| {
                        std::str::from_utf8(f.data).unwrap_or_else(|err| {
                            jcode_base::logging::debug(&format!(
                                "Denying invalid Cursor provider identifier: {err}"
                            ));
                            ""
                        })
                    })
                    .to_owned();
                variant = Some(ExecServerMessageVariant::McpAllowlistPrecheck {
                    provider_identifier,
                });
            }
            41 | 43 => {
                variant = Some(ExecServerMessageVariant::OtherAllowlistPrecheck(
                    field.field,
                ));
            }
            other => {
                if variant.is_none() {
                    variant = Some(ExecServerMessageVariant::Unknown(
                        other,
                        field.data.to_vec(),
                    ));
                }
            }
        }
    }

    let variant = variant.context("ExecServerMessage contained no execution oneof payload")?;
    // Both legacy numeric and newer string identities are supported. An
    // executable request must supply at least one usable correlation key.
    let id = id.unwrap_or(0);
    let exec_id = exec_id.unwrap_or_else(String::new);
    if matches!(variant, ExecServerMessageVariant::Mcp(_)) {
        anyhow::ensure!(
            id != 0 || !exec_id.trim().is_empty(),
            "Missing Cursor execution ID"
        );
    }
    Ok(ExecServerMessage {
        id,
        exec_id,
        variant,
    })
}
