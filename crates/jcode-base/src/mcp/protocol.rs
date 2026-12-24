// Purpose: Expose JSON-RPC envelopes and define capabilities, content blocks, server transports and request deadlines.
// Invariants: Tolerate unfamiliar content, redact remote targets and use the default timeout for zero or absent values.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/rpc.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/protocol_tests.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-app-core/src/tool/tests_part_05.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/client_pagination_tests.rs
// ├── crates/jcode-base/src/mcp/client_unit_tests.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/manager_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/pool/tests.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/protocol_tests.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/mcp/remote/transport_tests.rs
// ├── crates/jcode-base/src/mcp/remote_tests.rs
// ├── crates/jcode-base/src/mcp/schema_cache.rs
// ├── crates/jcode-base/src/mcp/schema_cache/shared_snapshot_tests.rs
// ├── crates/jcode-base/src/mcp/schema_cache_tests.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/mcp/trust_compat_tests.rs
// └── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
//! MCP Protocol types (JSON-RPC 2.0)

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod rpc;
pub use rpc::{JsonRpcError, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse};

/// MCP Initialize params
#[derive(Debug, Clone, Serialize)]
pub struct InitializeParams {
    #[serde(rename = "protocolVersion")]
    pub protocol_version: String,
    pub capabilities: ClientCapabilities,
    #[serde(rename = "clientInfo")]
    pub client_info: ClientInfo,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ClientCapabilities {}

#[derive(Debug, Clone, Serialize)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

/// MCP Initialize result
#[derive(Debug, Clone, Deserialize)]
pub struct InitializeResult {
    #[serde(rename = "protocolVersion")]
    pub protocol_version: String,
    pub capabilities: ServerCapabilities,
    #[serde(rename = "serverInfo")]
    pub server_info: Option<ServerInfo>,
    /// Usage guidance the server wants the model to see (Claude Code shows it
    /// under "MCP Server Instructions").
    #[serde(default)]
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ServerCapabilities {
    #[serde(default)]
    pub tools: Option<ToolsCapability>,
    #[serde(default)]
    pub resources: Option<ResourcesCapability>,
    #[serde(default)]
    pub prompts: Option<PromptsCapability>,
    #[serde(default)]
    pub experimental: Option<serde_json::Map<String, Value>>,
}

/// Capability a server declares to push `notifications/claude/channel`
/// messages into its session (Claude Code channels, e.g. claude-peers).
pub const CLAUDE_CHANNEL_CAPABILITY: &str = "claude/channel";

impl ServerCapabilities {
    /// Channel servers carry per-session identity, so they never run shared.
    pub fn is_channel_server(&self) -> bool {
        self.experimental
            .as_ref()
            .is_some_and(|experimental| experimental.contains_key(CLAUDE_CHANNEL_CAPABILITY))
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ToolsCapability {
    #[serde(rename = "listChanged", default)]
    pub list_changed: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ResourcesCapability {
    #[serde(default)]
    pub subscribe: bool,
    #[serde(rename = "listChanged", default)]
    pub list_changed: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PromptsCapability {
    #[serde(rename = "listChanged", default)]
    pub list_changed: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
}

/// MCP Tool definition from server
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDef {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// Behaviour hints (`readOnlyHint`, `destructiveHint`, `openWorldHint`, ...)
    /// shown next to the tool in `/mcp`, as Claude Code does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

/// tools/list result
#[derive(Debug, Clone, Deserialize)]
pub struct ToolsListResult {
    pub tools: Vec<McpToolDef>,
    #[serde(rename = "nextCursor", default)]
    pub next_cursor: Option<String>,
}

/// tools/call params
#[derive(Debug, Clone, Serialize)]
pub struct ToolCallParams {
    pub name: String,
    pub arguments: Value,
}

/// tools/call result
#[derive(Debug, Clone, Deserialize)]
pub struct ToolCallResult {
    pub content: Vec<ContentBlock>,
    #[serde(rename = "isError", default)]
    pub is_error: bool,
}

/// Content block in tool result
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum ContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
    #[serde(rename = "resource")]
    Resource { resource: ResourceContent },
    #[serde(rename = "resource_link")]
    ResourceLink {
        uri: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Any block type this client does not render (e.g. `audio`). Without it
    /// one unknown block failed the whole tool call.
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResourceContent {
    pub uri: String,
    #[serde(rename = "mimeType")]
    pub mime_type: Option<String>,
    pub text: Option<String>,
    pub blob: Option<String>,
}

/// MCP server configuration
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct McpServerConfig {
    /// Command for stdio servers. Empty for remote (HTTP/SSE) servers, which
    /// are reached at `url` instead.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    /// Whether this server can be shared across sessions (default: true).
    /// Stateless API wrappers (Todoist, Canvas) should be shared.
    /// Stateful servers (Playwright browser) should not be shared.
    #[serde(default = "default_shared")]
    pub shared: bool,
    /// Transport type, Claude Code compatible: "stdio" (default), "http" /
    /// "streamable-http" (MCP Streamable HTTP, falling back to legacy SSE),
    /// or "sse" (legacy HTTP+SSE). An entry with a `url` and no `command` is
    /// treated as "http" even without an explicit type.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// Endpoint URL for remote (HTTP/SSE) servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Extra HTTP headers sent with every request to a remote server (for
    /// example a static `Authorization: Bearer ...`). When no `Authorization`
    /// header is configured, jcode uses OAuth tokens from `jcode mcp login`.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub headers: std::collections::HashMap<String, String>,
    /// Whether this server is enabled (default: true). Disabled servers stay
    /// registered in config but are not spawned or connected at load time
    /// until re-enabled (issue #436). opencode-style `"enabled": false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Claude Code style alias: `"disabled": true`. Wins over `enabled` when
    /// both are present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    /// Per-request reply timeout in seconds for this server (tools/call,
    /// tools/list, initialize). Absent keeps the default of 30s. Servers whose
    /// tools legitimately run long (multi-engine web search, browser fetch, PDF
    /// extraction) can raise it here (issues #802, #1174).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// OAuth client settings for remote servers, Claude Code compatible:
    /// `"oauth": {"clientId": "...", "callbackPort": 3118}`. Needed for
    /// servers without dynamic client registration, such as Slack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthConfig>,
}

/// Pre-registered OAuth client for a remote MCP server. Only public (PKCE)
/// clients are supported, so there is deliberately no client secret field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthConfig {
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "client_id")]
    pub client_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "callback_port"
    )]
    pub callback_port: Option<u16>,
}

impl McpServerConfig {
    /// A config entry is stdio when it has a command and is not explicitly a
    /// remote (http/sse) transport.
    pub fn is_stdio(&self) -> bool {
        let transport = self.transport.as_deref().map(str::trim);
        transport.is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("stdio"))
            && !self.command.trim().is_empty()
    }

    fn explicit_remote_transport(&self) -> Option<RemoteTransport> {
        match self
            .transport
            .as_deref()?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "http" | "streamable-http" | "streamable_http" | "streamablehttp" => {
                Some(RemoteTransport::StreamableHttp)
            }
            "sse" => Some(RemoteTransport::LegacySse),
            _ => None,
        }
    }

    /// The remote transport for this entry, or `None` for stdio servers.
    /// An entry with only a `url` (no command, no type) is Streamable HTTP.
    pub fn remote_transport(&self) -> Option<RemoteTransport> {
        if let Some(kind) = self.explicit_remote_transport() {
            return Some(kind);
        }
        // Only infer HTTP when the transport is omitted. Explicit stdio or an
        // unknown type must not silently turn into a remote connection.
        if self
            .transport
            .as_deref()
            .is_some_and(|kind| !kind.trim().is_empty())
        {
            return None;
        }
        let has_url = self.url.as_deref().is_some_and(|u| !u.trim().is_empty());
        (has_url && self.command.trim().is_empty()).then_some(RemoteTransport::StreamableHttp)
    }

    /// Whether this is a remote (HTTP/SSE) server.
    pub fn is_remote(&self) -> bool {
        self.remote_transport().is_some()
    }

    /// Whether jcode can connect to this entry: a stdio command, or a remote
    /// transport with a URL.
    pub fn is_runnable(&self) -> bool {
        if self.is_stdio() {
            return true;
        }
        self.is_remote() && self.url.as_deref().is_some_and(|u| !u.trim().is_empty())
    }

    /// Short human description of where this server runs, safe to log (URL
    /// query strings are dropped because they may carry credentials).
    pub fn display_target(&self) -> String {
        if let Some(kind) = self.remote_transport() {
            let target = self
                .url
                .as_deref()
                .and_then(|raw| match url::Url::parse(raw) {
                    Ok(url) => Some(url),
                    Err(_) => {
                        crate::logging::debug("Cannot display invalid MCP target URL");
                        None
                    }
                });
            let target = target.and_then(|mut url| {
                if url.set_username("").is_err() || url.set_password(None).is_err() {
                    // Never display userinfo from an opaque, unsanitizable URL.
                    return None;
                }
                url.set_query(None);
                url.set_fragment(None);
                Some(url.to_string())
            });
            format!(
                "{} {}",
                kind.label(),
                target.as_deref().unwrap_or("[invalid URL]")
            )
        } else {
            format!("{} {:?}", self.command, self.args)
        }
    }

    /// Whether this server should be spawned/connected automatically.
    /// Defaults to true. `"disabled": true` (Claude Code style) wins over
    /// `"enabled"` (opencode style) when both are present. Disabled servers
    /// stay in config and can still be connected on demand by name.
    pub fn is_enabled(&self) -> bool {
        if let Some(disabled) = self.disabled {
            return !disabled;
        }
        self.enabled.unwrap_or(true)
    }
}

/// Remote MCP transport flavors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteTransport {
    /// MCP Streamable HTTP (spec 2025-03-26 and later). Falls back to legacy
    /// SSE when the server rejects the initial POST.
    StreamableHttp,
    /// Legacy HTTP+SSE transport (spec 2024-11-05).
    LegacySse,
}

impl RemoteTransport {
    pub fn label(self) -> &'static str {
        match self {
            Self::StreamableHttp => "http",
            Self::LegacySse => "sse",
        }
    }
}

fn default_shared() -> bool {
    true
}

/// Default reply timeout when a server config does not set `timeout_secs`.
pub const DEFAULT_MCP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Resolve the per-request reply timeout for a server config.
pub fn request_timeout_for(config: &McpServerConfig) -> std::time::Duration {
    config
        .timeout_secs
        .filter(|secs| *secs > 0)
        .map(std::time::Duration::from_secs)
        .unwrap_or(DEFAULT_MCP_REQUEST_TIMEOUT)
}

mod config;
mod load;
mod sources;
pub use config::*;

#[cfg(test)]
#[path = "plugin_config_tests.rs"]
mod plugin_config_tests;

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod protocol_tests;
