//! Purpose: Correlate concurrent requests, deliver channel messages and refresh the shared tool catalog.
//! Invariants: Cancelled requests release their waiters and only a fully validated catalog replaces the last good snapshot.
//! Outbound module/file tree:
//! crates/jcode-base/src/mcp/client/handle.rs
//! ├── crates/jcode-base/src/mcp/client.rs
//! ├── crates/jcode-base/src/mcp/protocol.rs
//! ├── crates/jcode-base/src/process_memory.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]

use super::*;

/// Removes waiters on timeout, send failure and cancellation of the caller.
struct PendingRequest {
    id: u64,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>>,
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.pending.try_lock() {
            pending.remove(&self.id);
        } else if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let pending = Arc::clone(&self.pending);
            let id = self.id;
            runtime.spawn(async move {
                pending.lock().await.remove(&id);
            });
        }
    }
}

impl McpHandle {
    pub(super) fn new(
        name: &str,
        config: &McpServerConfig,
        pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>>,
        closed: Arc<AtomicBool>,
        writer_tx: mpsc::Sender<String>,
    ) -> Self {
        Self {
            name: name.to_string(),
            request_id: Arc::new(AtomicU64::new(1)),
            pending,
            closed,
            writer_tx,
            server_info: Arc::new(std::sync::RwLock::new(None)),
            instructions: Arc::new(std::sync::RwLock::new(None)),
            capabilities: Arc::new(std::sync::RwLock::new(ServerCapabilities::default())),
            tools: Arc::new(std::sync::RwLock::new(Vec::new())),
            request_timeout: request_timeout_for(config),
            channel_route: Arc::default(),
        }
    }

    /// Send a request and wait for response
    pub async fn request(&self, method: &str, params: Option<Value>) -> Result<JsonRpcResponse> {
        let id = self.request_id.fetch_add(1, Ordering::SeqCst);
        let request = JsonRpcRequest::new(id, method, params);

        let msg = serde_json::to_string(&request)? + "\n";
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if self.closed.load(Ordering::SeqCst) {
                anyhow::bail!("MCP server '{}' exited (connection closed)", self.name);
            }
            pending.insert(id, tx);
        }
        let _cleanup = PendingRequest {
            id,
            pending: Arc::clone(&self.pending),
        };
        // Include channel backpressure in the deadline, not just the reply.
        let response = tokio::time::timeout(self.request_timeout, async {
            self.writer_tx.send(msg).await.context("Failed to send request")?;
            rx.await.with_context(|| format!("MCP server '{}' exited (connection closed)", self.name))
        })
        .await
        .with_context(|| format!(
            "Request timeout after {}s (raise `timeout_secs` for MCP server '{}' if its tools legitimately run longer)",
            self.request_timeout.as_secs(), self.name
        ))??;

        if let Some(err) = &response.error {
            anyhow::bail!("MCP error {}: {}", err.code, err.message);
        }

        Ok(response)
    }

    /// Call a tool
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolCallResult> {
        let arguments = if arguments.is_null() {
            Value::Object(serde_json::Map::new())
        } else {
            arguments
        };
        let params = ToolCallParams {
            name: name.to_string(),
            arguments,
        };

        let response = self
            .request("tools/call", Some(serde_json::to_value(params)?))
            .await?;

        let result = response.result.context("No result from tool call")?;
        let tool_result: ToolCallResult = serde_json::from_value(result)?;

        Ok(tool_result)
    }

    /// Whether the server declared the `claude/channel` capability.
    pub fn is_channel_server(&self) -> bool {
        self.capabilities
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_channel_server()
    }

    /// Route this server's channel messages to `session_id`, flushing any
    /// that arrived before the owner was known.
    pub fn set_channel_owner(&self, session_id: &str) {
        let mut route = self
            .channel_route
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        route.owner = Some(session_id.to_string());
        if !route.project_is_current(&self.name) {
            route.pending.clear();
            return;
        }
        for notification in route.pending.drain(..) {
            publish_channel_message(session_id, notification);
        }
    }

    pub(in crate::mcp) fn bind_channel_project(
        &self,
        root: std::path::PathBuf,
        config: McpServerConfig,
    ) {
        self.channel_route
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .project = Some((root, config));
    }

    /// Whether the transport can no longer deliver replies. Closed handles
    /// must be replaced by a fresh connection, never used to replay a call.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst) || self.writer_tx.is_closed()
    }

    /// Get the server name
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get server info
    pub fn server_info(&self) -> Option<ServerInfo> {
        self.server_info
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Instructions from the server's `initialize` result, if any.
    pub fn instructions(&self) -> Option<String> {
        self.instructions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Get available tools
    pub fn tools(&self) -> Vec<McpToolDef> {
        self.tools
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Refresh the complete catalog, preserving the last good snapshot on failure.
    pub async fn refresh_tools(&self) -> Result<()> {
        const MAX_PAGES: usize = 100;
        const MAX_TOOLS: usize = 10_000;
        const MAX_CATALOG_BYTES: usize = 32 * 1024 * 1024;
        let tools = tokio::time::timeout(self.request_timeout, async {
            let mut tools = Vec::new();
            let mut cursor: Option<String> = None;
            let mut cursors = std::collections::HashSet::new();
            let mut names = std::collections::HashSet::new();
            let mut bytes = 0usize;
            for _ in 0..MAX_PAGES {
                let params = cursor
                    .as_ref()
                    .map(|cursor| serde_json::json!({"cursor":cursor}));
                let result = self
                    .request("tools/list", params)
                    .await?
                    .result
                    .context("MCP tools/list response has no result")?;
                bytes = bytes.saturating_add(crate::process_memory::estimate_json_bytes(&result));
                anyhow::ensure!(
                    bytes <= MAX_CATALOG_BYTES,
                    "MCP tool catalog exceeds 32 MiB"
                );
                let page: ToolsListResult = serde_json::from_value(result)?;
                anyhow::ensure!(
                    tools.len().saturating_add(page.tools.len()) <= MAX_TOOLS,
                    "MCP tool catalog exceeds 10000 tools"
                );
                for tool in page.tools {
                    anyhow::ensure!(
                        names.insert(tool.name.clone()),
                        "MCP tools/list returned a duplicate tool name"
                    );
                    tools.push(tool);
                }
                match page.next_cursor {
                    Some(next) => {
                        anyhow::ensure!(
                            cursors.insert(next.clone()),
                            "MCP tools/list repeated a cursor"
                        );
                        cursor = Some(next);
                    }
                    None => return Ok::<_, anyhow::Error>(tools),
                }
            }
            anyhow::bail!("MCP tool catalog exceeds 100 pages")
        })
        .await
        .with_context(|| format!("MCP server '{}' catalog refresh timed out", self.name))??;
        *self
            .tools
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = tools;

        Ok(())
    }
}
