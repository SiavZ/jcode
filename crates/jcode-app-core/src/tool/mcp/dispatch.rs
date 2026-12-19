// Purpose: Implement the unified mcp tool schema and route search, call, list, connect, disconnect, reload, inspect and OAuth status or logout actions.
// Invariants: Every action rechecks session MCP policy, connection changes hold the change mutex and plugin refresh reader and are refused in planning mode, and interactive OAuth login always fails as CLI-only.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mcp/connections.rs
// ├── crates/jcode-app-core/src/tool/mcp/discovery.rs
// ├── crates/jcode-app-core/src/tool/mcp_inspect.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

#[async_trait]
impl Tool for McpManagementTool {
    fn name(&self) -> &str {
        "mcp"
    }

    fn description(&self) -> &str {
        "Search and call MCP (Model Context Protocol) tools, or manage servers. Search returns tool names and input schemas. Interactive OAuth login is CLI-only: `jcode mcp login <configured-server>`."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "intent": crate::tool::intent_schema_property(),
                "action": {
                    "type": "string",
                    "enum": ["search", "call", "list", "connect", "disconnect", "reload", "status", "logout"],
                    "description": "Action."
                },
                "server": {
                    "type": "string",
                    "description": "Server name. Optional exact filter for search, required for call."
                },
                "query": {"type": "string", "description": "Search: optional name or description keywords."},
                "tool": {"type": "string", "description": "Call: required raw tool name returned by search."},
                "arguments": {"type": "object", "additionalProperties": true, "description": "Call: arguments matching the discovered input schema."},
                "command": {
                    "type": "string",
                    "description": "Stdio server command. Mutually exclusive with url."
                },
                "args": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command args."
                },
                "env": {
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": "Server env."
                },
                "url": {
                    "type": "string",
                    "description": "HTTP(S) MCP endpoint for an ad hoc remote connect, or OAuth status/logout. Omit command/url to connect a configured server by name."
                },
                "headers": {
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": "HTTP headers for an ad hoc remote connect. A static Authorization header overrides stored OAuth credentials."
                },
                "transport": {
                    "type": "string",
                    "enum": ["stdio", "http", "sse"],
                    "description": "Ad hoc transport. Remote URLs default to Streamable HTTP with legacy SSE fallback."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        // Reuse the internal surfaces, including their identity, SDK override,
        // output-budget and per-tool policy checks. Do not route back through
        // Registry::execute: this call already owns the in-flight marker.
        let surface = match input.get("action").and_then(Value::as_str) {
            Some("search") => Some("mcp_search"),
            Some("call") => Some("mcp_call"),
            _ => None,
        };
        if let Some(surface) = surface {
            crate::tool::ensure_mcp_action_allowed(&ctx.session_id, surface)?;
            return if surface == "mcp_search" {
                McpSearchTool {
                    manager: self.manager.clone(),
                    registry: self.registry.clone(),
                }
                .execute(input, ctx)
                .await
            } else {
                McpCallTool {
                    manager: self.manager.clone(),
                    registry: self.registry.clone(),
                }
                .execute(input, ctx)
                .await
            };
        }
        crate::tool::ensure_mcp_action_allowed(&ctx.session_id, "mcp")?;
        let params: McpToolInput = serde_json::from_value(input)?;
        let _change = match params.action.as_str() {
            "connect" | "disconnect" | "reload" => Some(self.connection_changes.lock().await),
            _ => None,
        };
        crate::tool::ensure_mcp_action_allowed(&ctx.session_id, "mcp")?;
        let registry = self
            .registry
            .as_ref()
            .and_then(|registry| registry.upgrade());
        // Registration and plugin reload hold the writer through reconciliation.
        // Acquire before manager reads, and keep it through catalog publication:
        // a queued writer must not race a reused manager's configuration snapshot.
        let registration = match (&registry, params.action.as_str()) {
            (Some(registry), "connect" | "disconnect" | "reload") => {
                Some(registry.plugin_mcp_refresh.read().await)
            }
            _ => None,
        };
        if let Some(current) = registration.as_ref().and_then(|state| state.as_ref()) {
            anyhow::ensure!(
                Arc::ptr_eq(&current.manager, &self.manager),
                "MCP management registration was replaced; retry the action"
            );
        }
        // A queued registration writer is another permission-changing await.
        crate::tool::ensure_mcp_action_allowed(&ctx.session_id, "mcp")?;
        if matches!(params.action.as_str(), "connect" | "disconnect" | "reload") {
            anyhow::ensure!(
                crate::tool::policy::session_execution_mode(&ctx.session_id).mode
                    != crate::tool::policy::SessionExecutionMode::Planning,
                "Planning permits management inspection only"
            );
        }
        let started = std::time::Instant::now();
        let action = params.action.clone();
        let server = params.server.clone().unwrap_or_else(|| "none".to_string());
        crate::logging::event_info(
            "MCP_LIFECYCLE",
            vec![
                ("phase", "management_start".to_string()),
                ("action", action.clone()),
                ("server", server.clone()),
                ("session_id", ctx.session_id.clone()),
                ("tool_call_id", ctx.tool_call_id.clone()),
            ],
        );

        let result = match params.action.as_str() {
            "list" => self.list_servers().await,
            "connect" => self.connect_server(params, &ctx.session_id).await,
            "disconnect" => self.disconnect_server(params).await,
            "reload" => self.reload_config(&ctx.session_id).await,
            "inspect" => self.inspect_servers().await,
            "status" | "logout" => self.oauth_action(params).await,
            "login" => anyhow::bail!(
                "Interactive MCP OAuth login is CLI-only. Run `jcode mcp login <configured-server>` in a terminal (add --no-browser to print the authorization URL). No browser was opened."
            ),
            _ => Ok(ToolOutput::new(format!(
                "Unknown action: {}. Use 'search', 'call', 'list', 'connect', 'disconnect', 'reload', 'status', or 'logout'.",
                params.action
            ))),
        };

        match &result {
            Ok(_) => crate::logging::event_info(
                "MCP_LIFECYCLE",
                vec![
                    ("phase", "management_done".to_string()),
                    ("action", action),
                    ("server", server),
                    ("session_id", ctx.session_id),
                    ("tool_call_id", ctx.tool_call_id),
                    ("status", "ok".to_string()),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            ),
            Err(error) => crate::logging::event_warn(
                "MCP_LIFECYCLE",
                vec![
                    ("phase", "management_done".to_string()),
                    ("action", action),
                    ("server", server),
                    ("session_id", ctx.session_id),
                    ("tool_call_id", ctx.tool_call_id),
                    ("status", "error".to_string()),
                    ("error", error.to_string()),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            ),
        }

        result
    }
}

impl McpManagementTool {
    async fn oauth_action(&self, params: McpToolInput) -> Result<ToolOutput> {
        let configured =
            if let Some(name) = params.server.as_deref().filter(|_| params.url.is_none()) {
                self.manager
                    .read()
                    .await
                    .config()
                    .servers
                    .get(name)
                    .cloned()
            } else {
                None
            };
        if params.url.is_none()
            && configured
                .as_ref()
                .is_some_and(|server| !server.is_remote())
        {
            anyhow::bail!("OAuth status/logout is only supported for remote MCP servers");
        }
        let url = params
            .url
            .as_deref()
            .or_else(|| configured.as_ref().and_then(|server| server.url.as_deref()))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Supply a configured remote 'server' or its 'url' for OAuth status/logout"
                )
            })?;
        validate_remote_url(url)?;
        // A configured server name selects that server's own credentials. A raw
        // URL addresses the shared entry older versions stored under it.
        let target = match params.server.as_deref().filter(|_| configured.is_some()) {
            Some(name) => crate::mcp::oauth::Target::server(name, url),
            None => crate::mcp::oauth::Target::url(url),
        };
        if params.action == "logout" {
            let removed = crate::mcp::oauth::logout_for(target)?;
            return Ok(ToolOutput::new(format!("{}. Static headers and existing connections are unchanged. This only forgets local OAuth credentials, not server-side authorization. Disconnect/reconnect active servers to stop using the old token.",
                if removed { "Removed local OAuth credentials" } else { "No local OAuth credentials stored" }))
                .with_title("MCP: OAuth logout"));
        }
        let static_auth = params
            .headers
            .as_ref()
            .or_else(|| configured.as_ref().map(|server| &server.headers))
            .is_some_and(|headers| {
                headers
                    .keys()
                    .any(|name| name.eq_ignore_ascii_case("authorization"))
            });
        let status = if static_auth {
            "Static Authorization header configured (takes precedence over OAuth)"
        } else if crate::mcp::oauth::status_for(target)?.logged_in {
            "OAuth credentials stored (not a connection or token-validity check)"
        } else {
            "No OAuth credentials stored. To sign in, run `jcode mcp login <configured-server>` in a terminal."
        };
        Ok(ToolOutput::new(status).with_title("MCP: OAuth status"))
    }

    async fn list_servers(&self) -> Result<ToolOutput> {
        let manager = self.manager.read().await;
        let servers = manager.connected_servers().await;
        let all_tools = manager.all_tools().await;
        // Configured-but-not-connected servers, including disabled ones
        // (issue #436), so the full config state is visible.
        let mut configured: Vec<(String, bool)> = manager
            .config()
            .servers
            .iter()
            .filter(|(name, _)| !servers.contains(name))
            .map(|(name, cfg)| (name.clone(), cfg.is_enabled()))
            .collect();
        configured.sort();

        if servers.is_empty() && configured.is_empty() {
            return Ok(ToolOutput::new(
                "No MCP servers connected.\n\n\
                To connect a server, use:\n\
                {\"action\": \"connect\", \"server\": \"name\", \"command\": \"/path/to/server\", \"args\": []}\n\n\
                Or add servers to ~/.jcode/mcp.json or .jcode/mcp.json and use {\"action\": \"reload\"}.\n\
                .claude/mcp.json is also supported for compatibility."
            ).with_title("MCP: No servers"));
        }

        // Names only: full descriptions for every tool of every server cost
        // tens of thousands of tokens. `mcp action=search` returns descriptions and
        // schemas for the tools the agent actually needs.
        let mut output = String::new();
        output.push_str(&format!(
            "Connected MCP servers: {} ({} tools)\n\n",
            servers.len(),
            all_tools
                .iter()
                .filter(|(owner, _)| servers.contains(owner))
                .count()
        ));

        let names = crate::mcp::dispatch_names(&all_tools);
        let registry = self.registry.as_ref().and_then(|r| r.upgrade());
        for server in &servers {
            // Callable aliases, which differ from raw names when servers collide.
            let server_tools: Vec<String> = all_tools
                .iter()
                .zip(&names)
                .filter(|((owner, _), _)| owner == server)
                .map(|((_, tool), fallback)| {
                    registry
                        .as_ref()
                        .and_then(|r| r.mcp_alias(server, &tool.name))
                        .unwrap_or_else(|| fallback.clone())
                })
                .collect();
            output.push_str(&format!(
                "## {} ({} tool{})\n",
                server,
                server_tools.len(),
                if server_tools.len() == 1 { "" } else { "s" }
            ));
            if server_tools.is_empty() {
                output.push_str("(no tools)\n");
            } else {
                output.push_str(&server_tools.join(", "));
                output.push('\n');
            }
            output.push('\n');
        }
        if !servers.is_empty() {
            output.push_str(
                "Use mcp action=search with a server or query for descriptions and input schemas.\n\n",
            );
        }

        if !configured.is_empty() {
            output.push_str("Configured but not connected:\n");
            for (name, enabled) in &configured {
                if *enabled {
                    output.push_str(&format!(
                        "  - {} (enabled; connect with {{\"action\": \"connect\", \"server\": \"{}\"}})\n",
                        name, name
                    ));
                } else {
                    output.push_str(&format!(
                        "  - {} (disabled in config; connect on demand with {{\"action\": \"connect\", \"server\": \"{}\"}})\n",
                        name, name
                    ));
                }
            }
        }

        Ok(ToolOutput::new(output).with_title("MCP: Server list"))
    }
}
