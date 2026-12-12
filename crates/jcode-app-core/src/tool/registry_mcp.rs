//! Purpose: Reconcile session MCP snapshots while preserving unchanged live connections.
use super::*;

impl Registry {
    /// Only a definitely fresh registration may run on the request reader.
    pub(crate) fn mcp_registration_needs_background_update(&self) -> bool {
        match self.plugin_mcp_refresh.try_read() {
            Ok(registration) => registration.is_some(),
            Err(_) => true,
        }
    }

    /// Like [`Self::register_mcp_tools`], but resolves project-local MCP config
    /// (`.mcp.json`, `.jcode/mcp.json`, `.claude/mcp.json`) against
    /// `working_dir` instead of the server process cwd. Remote/client sessions
    /// must pass their session working directory here (issue #420).
    pub async fn register_mcp_tools_for_dir(
        &self,
        event_tx: Option<tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>>,
        shared_pool: Option<std::sync::Arc<crate::mcp::SharedMcpPool>>,
        session_id: Option<String>,
        working_dir: Option<std::path::PathBuf>,
    ) {
        use crate::mcp::McpManager;
        use std::sync::Arc;
        use tokio::sync::RwLock;

        let session_servers = match session_id.as_deref() {
            Some(session) => crate::session_env::session_mcp_servers(session),
            None => Default::default(),
        };
        let fresh = if let Some(pool) = shared_pool {
            let sid = session_id.clone().unwrap_or_else(|| "unknown".to_string());
            McpManager::with_shared_pool_for_dir(pool, sid, working_dir)
        } else {
            McpManager::for_dir(working_dir)
        }
        .with_session_servers(session_servers);
        // Reuse the manager already retained for plugin refresh. This same writer
        // serializes subscription snapshots with prompt-boundary reconciliation.
        let mut registration = self.plugin_mcp_refresh.write().await;
        let previous = registration
            .as_ref()
            .map(|state| Arc::clone(&state.manager));
        let reuse = match &previous {
            Some(previous) => previous.read().await.same_context(&fresh),
            None => false,
        };
        let (mcp_manager, changed) = if let Some(previous) = previous.filter(|_| reuse) {
            let changed = match previous.write().await.reconcile_config(fresh).await {
                Ok(changed) => changed,
                Err(error) => {
                    crate::logging::warn(&format!(
                        "MCP configuration reconciliation failed: {error:#}"
                    ));
                    return;
                }
            };
            if changed.is_empty() {
                if let Some(tx) = &event_tx {
                    let mut counts = std::collections::BTreeMap::<String, usize>::new();
                    for (name, _) in previous.read().await.all_tools().await {
                        *counts.entry(name).or_default() += 1;
                    }
                    if let Err(error) = tx.send(crate::protocol::ServerEvent::McpStatus {
                        servers: counts
                            .into_iter()
                            .map(|(name, count)| format!("{name}:{count}"))
                            .collect(),
                    }) {
                        crate::logging::debug(&format!("MCP status receiver closed: {error}"));
                    }
                }
                if let Some(expected) = self.tools.read().await.get("mcp").cloned() {
                    let registry = self.clone();
                    let manager = Arc::clone(&previous);
                    tokio::spawn(crate::hooks::inherit_client_terminal_env(async move {
                        let configs: Vec<_> = manager
                            .read()
                            .await
                            .config()
                            .servers
                            .iter()
                            .filter(|(_, c)| c.is_enabled())
                            .map(|(n, c)| (n.clone(), c.clone()))
                            .collect();
                        // Join existing attempts too: an unchanged reconnect must not announce ready early.
                        let results =
                            futures::future::join_all(configs.iter().map(|(name, config)| async {
                                manager.read().await.connect(name, config).await
                            }))
                            .await;
                        for error in results.into_iter().filter_map(Result::err) {
                            crate::logging::warn(&format!(
                                "MCP reconnect readiness failed: {error:#}"
                            ));
                        }
                        registry
                            .publish_mcp_ready(&event_tx, &session_id, &manager, &expected)
                            .await;
                    }));
                }
                return;
            }
            (previous, Some(changed))
        } else {
            (Arc::new(RwLock::new(fresh)), None)
        };
        *registration = Some(PluginMcpRefresh::new(Arc::clone(&mcp_manager)));
        // An unchanged manager keeps its registration identity so already-running
        // handshakes for its unchanged servers can still publish their tools.
        let retained_tool = if changed.is_some() {
            self.tools.read().await.get("mcp").cloned()
        } else {
            None
        };
        let mcp_tool: Arc<dyn Tool> = retained_tool.unwrap_or_else(|| {
            Arc::new(
                mcp::McpManagementTool::new(Arc::clone(&mcp_manager)).with_registry(self.clone()),
            )
        });
        self.register("mcp".to_string(), Arc::clone(&mcp_tool))
            .await;
        if let Some(changed) = &changed {
            self.refresh_mcp_tools(Vec::new(), changed).await;
        } else {
            self.reconcile_mcp_tools(Vec::new()).await;
        }
        self.register(
            "mcp_search".to_string(),
            Arc::new(mcp::McpSearchTool::new(Arc::clone(&mcp_manager)).with_registry(self.clone()))
                as Arc<dyn Tool>,
        )
        .await;
        self.register(
            "mcp_call".to_string(),
            Arc::new(mcp::McpCallTool::new(Arc::clone(&mcp_manager)).with_registry(self.clone()))
                as Arc<dyn Tool>,
        )
        .await;

        // Check if we have enabled servers to connect to. Disabled servers stay
        // configured (visible to the mcp management tool, connectable by name)
        // but are not spawned, advertised, or shown as connecting (issue #436).
        let (enabled_count, disabled_count) = {
            let manager = mcp_manager.read().await;
            let enabled = manager
                .config()
                .servers
                .values()
                .filter(|cfg| cfg.is_enabled())
                .count();
            (enabled, manager.config().servers.len() - enabled)
        };

        if disabled_count > 0 {
            crate::logging::info(&format!(
                "MCP: {} disabled server(s) in config (kept, not spawned)",
                disabled_count
            ));
        }

        if enabled_count > 0 {
            crate::logging::info(&format!("MCP: Found {} server(s) in config", enabled_count));

            // Send immediate "connecting" status so the TUI shows loading state
            // Server names with count 0 means "connecting..."
            if let Some(ref tx) = event_tx {
                let server_names: Vec<String> = {
                    let manager = mcp_manager.read().await;
                    manager
                        .config()
                        .servers
                        .iter()
                        .filter(|(_, cfg)| cfg.is_enabled())
                        .map(|(name, _)| format!("{}:0", name))
                        .collect()
                };
                if let Err(error) = tx.send(crate::protocol::ServerEvent::McpStatus {
                    servers: server_names,
                }) {
                    crate::logging::debug(&format!("MCP status receiver closed: {error}"));
                }
            }

            // Advertise-early: register proxy tools for each configured server
            // from the on-disk schema cache *before* connections settle, so the
            // first locked tool snapshot already contains MCP tools and we avoid
            // the intentional prompt-cache miss entirely (#206 Phase 2). The
            // proxies connect-on-first-call. Servers with no cached schemas yet
            // (cold start, or reconfigured) fall back to the post-connect
            // registration + one-shot late-register rebuild below.
            let schema_cache = crate::mcp::McpSchemaCache::load();
            let mut advertised_servers: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            {
                let config_servers: Vec<(String, crate::mcp::McpServerConfig)> = {
                    let manager = mcp_manager.read().await;
                    manager
                        .config()
                        .servers
                        .iter()
                        .filter(|(name, cfg)| {
                            cfg.is_enabled()
                                && changed.as_ref().is_none_or(|names| names.contains(name))
                        })
                        .map(|(name, cfg)| (name.clone(), cfg.clone()))
                        .collect()
                };
                let mut advertised_tool_count = 0usize;
                let mut cached_tools = Vec::new();
                for (server, cfg) in &config_servers {
                    if let Some(cached) = schema_cache.tools_for(server, cfg) {
                        advertised_tool_count += cached.len();
                        cached_tools
                            .extend(cached.iter().cloned().map(|tool| (server.clone(), tool)));
                        advertised_servers.insert(server.clone());
                    }
                }
                let cached = crate::mcp::create_mcp_tools_from_cached_many(
                    &cached_tools,
                    Arc::clone(&mcp_manager),
                );
                if let Some(changed) = &changed {
                    self.refresh_mcp_tools(cached, changed).await;
                } else {
                    self.reconcile_mcp_tools(cached).await;
                }
                if advertised_tool_count > 0 {
                    crate::logging::info(&format!(
                        "MCP: advertised {} cached tool(s) from {} server(s) at spawn \
                         (connect-on-first-call); zero prompt-cache miss expected (#206)",
                        advertised_tool_count,
                        advertised_servers.len()
                    ));
                    // Reflect the advertised tools in the status indicator
                    // immediately so the UI shows them before connections settle.
                    if let Some(ref tx) = event_tx {
                        let mut counts: std::collections::BTreeMap<String, usize> =
                            std::collections::BTreeMap::new();
                        for (server, cfg) in &config_servers {
                            if let Some(cached) = schema_cache.tools_for(server, cfg) {
                                counts.insert(server.clone(), cached.len());
                            }
                        }
                        let servers: Vec<String> = counts
                            .into_iter()
                            .map(|(name, count)| format!("{}:{}", name, count))
                            .collect();
                        if let Err(error) =
                            tx.send(crate::protocol::ServerEvent::McpStatus { servers })
                        {
                            crate::logging::debug(&format!("MCP status receiver closed: {error}"));
                        }
                    }
                }
            }

            // Publish each completed connection independently. A slow handshake
            // must not hide an already-connected peer until an entire batch ends.
            let registry = self.clone();
            // MCP children take this client's identity (see McpManager), and
            // task-locals do not cross `tokio::spawn` on their own.
            tokio::spawn(crate::hooks::inherit_client_terminal_env(async move {
                use futures::StreamExt;

                let configs: Vec<_> = mcp_manager
                    .read()
                    .await
                    .config()
                    .servers
                    .iter()
                    .filter(|(name, cfg)| {
                        cfg.is_enabled()
                            && changed.as_ref().is_none_or(|names| names.contains(name))
                    })
                    .map(|(name, cfg)| (name.clone(), cfg.clone()))
                    .collect();
                let mut connections = futures::stream::FuturesUnordered::new();
                for (name, config) in configs {
                    let manager = Arc::clone(&mcp_manager);
                    // Own task per connect: its read guard must still be
                    // released while the loop below waits behind a writer.
                    connections.push(tokio::spawn(crate::hooks::inherit_client_terminal_env(
                        async move {
                            let manager = manager.read().await;
                            // A prompt-boundary plugin reload may have removed or
                            // replaced this startup snapshot while it was queued.
                            let result =
                                if manager.config().servers.get(&name).is_some_and(|current| {
                                    current.is_enabled() && current == &config
                                }) {
                                    manager.connect(&name, &config).await
                                } else {
                                    return (name, Ok(()));
                                };
                            (name, result)
                        },
                    )));
                }

                // Prune cache entries for servers no longer configured, once.
                {
                    let configured: Vec<String> = mcp_manager
                        .read()
                        .await
                        .config()
                        .servers
                        .keys()
                        .cloned()
                        .collect();
                    let mut cache = crate::mcp::McpSchemaCache::load();
                    if cache.retain_servers(&configured) {
                        cache.save();
                    }
                }
                let mut server_counts: std::collections::BTreeMap<String, usize> =
                    std::collections::BTreeMap::new();
                for (name, _) in mcp_manager.read().await.all_tools().await {
                    *server_counts.entry(name).or_default() += 1;
                }
                while let Some(joined) = connections.next().await {
                    let Ok((name, result)) = joined else {
                        continue;
                    };
                    if let Err(error) = result {
                        crate::logging::event_rate_limited(
                            crate::logging::LogLevel::Error,
                            &format!("mcp_register_failed:{name}"),
                            std::time::Duration::from_secs(60),
                            "MCP_REGISTER_FAILED",
                            vec![("server", name), ("error", format!("{error:#}"))],
                        );
                        continue;
                    }
                    crate::logging::info(&format!("MCP: Connected to '{name}'"));

                    // Only this server changed. Rebuilding every server's
                    // proxies and re-reconciling the whole schema cache on each
                    // of ~13 connections per session made a reload storm spend
                    // most of its CPU here.
                    let handler_cpu = crate::server::thread_cpu_ms();
                    let handler_start = std::time::Instant::now();
                    let manager = mcp_manager.read().await;
                    let Some(defs) = manager.server_tools(&name).await else {
                        continue;
                    };
                    let defs_cpu = crate::server::thread_cpu_ms() - handler_cpu;
                    let tools = crate::mcp::create_mcp_tools_from_cached(
                        &name,
                        &defs,
                        Arc::clone(&mcp_manager),
                    );
                    // Servers with no tools are not listed, matching the
                    // previous count-by-tool-identity status.
                    if tools.is_empty() {
                        server_counts.remove(&name);
                    } else {
                        server_counts.insert(name.clone(), tools.len());
                    }
                    let build_cpu = crate::server::thread_cpu_ms() - handler_cpu;
                    if !registry
                        .refresh_mcp_tools_inner(
                            tools,
                            std::slice::from_ref(&name),
                            true,
                            Some(&mcp_tool),
                        )
                        .await
                    {
                        // Every connect owns a task. Keep draining retired results so
                        // their guards and child processes are released normally.
                        continue;
                    }
                    drop(manager);
                    let refresh_cpu = crate::server::thread_cpu_ms() - handler_cpu;

                    let refresh_ms = handler_start.elapsed().as_millis();
                    // Keep the on-disk schema cache in sync so the next spawn can
                    // advertise up-to-date tools with zero cache miss (#206).
                    // A connected server with zero tools is still cached so a
                    // later startup cannot advertise removed tools.
                    let config = mcp_manager
                        .read()
                        .await
                        .config()
                        .servers
                        .get(&name)
                        .cloned();
                    if let Some(config) = config
                        && crate::mcp::McpSchemaCache::sync_server(&name, &config, &defs)
                    {
                        crate::logging::info(
                            "MCP: updated on-disk tool-schema cache from live connection (#206)",
                        );
                    }

                    crate::logging::info(&format!(
                        "[TIMING] mcp_connected: server={}, tools={}, refresh={}ms, total={}ms, cpu~{:.0}ms (defs~{:.0} build~{:.0} refresh~{:.0})",
                        name,
                        server_counts.get(&name).copied().unwrap_or(0),
                        refresh_ms,
                        handler_start.elapsed().as_millis(),
                        crate::server::thread_cpu_ms() - handler_cpu,
                        defs_cpu,
                        build_cpu,
                        refresh_cpu,
                    ));
                    // Notify client of MCP status
                    if let Some(ref tx) = event_tx {
                        let servers: Vec<String> = server_counts
                            .iter()
                            .map(|(name, count)| format!("{}:{}", name, count))
                            .collect();
                        if let Err(error) =
                            tx.send(crate::protocol::ServerEvent::McpStatus { servers })
                        {
                            crate::logging::debug(&format!("MCP status receiver closed: {error}"));
                        }
                    }
                }
                registry
                    .publish_mcp_ready(&event_tx, &session_id, &mcp_manager, &mcp_tool)
                    .await;
            }));
        } else {
            self.publish_mcp_ready(&event_tx, &session_id, &mcp_manager, &mcp_tool)
                .await;
        }
    }

    async fn publish_mcp_ready(
        &self,
        event_tx: &Option<tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>>,
        session_id: &Option<String>,
        manager: &Arc<tokio::sync::RwLock<crate::mcp::McpManager>>,
        expected: &Arc<dyn Tool>,
    ) {
        let (Some(tx), Some(session_id)) = (event_tx, session_id) else {
            return;
        };
        let manager = manager.read().await;
        let connected = manager.connected_servers().await;
        let mut failed_servers: Vec<_> = manager
            .config()
            .servers
            .iter()
            .filter(|(name, config)| config.is_enabled() && !connected.contains(name))
            .map(|(name, _)| name.clone())
            .collect();
        failed_servers.sort();
        let tool_count = manager.all_tools().await.len();
        // A retired registration cannot announce readiness for its replacement.
        let tools = self.tools.read().await;
        if tools
            .get("mcp")
            .is_some_and(|current| Arc::ptr_eq(current, expected))
            && tx
                .send(crate::protocol::ServerEvent::McpReady {
                    session_id: session_id.clone(),
                    tool_count,
                    failed_servers,
                })
                .is_err()
        {
            crate::logging::debug("MCP readiness observer disconnected");
        }
    }
}

#[cfg(test)]
#[path = "registry_mcp_ready_tests.rs"]
mod ready_tests;
