// Purpose: Decide whether jcode run loads MCP servers and wait for servers without a cached schema.
// Invariants: The wait has an upper limit and can be turned off by environment variable.
// Outbound module/file tree:
// src/cli/commands/run_mcp_wait.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── src/cli/mcp_startup_tests.rs
/// Whether headless `jcode run` should load MCP servers from `~/.jcode/mcp.json`.
/// Enabled by default; set `JCODE_RUN_MCP=0` (or `false`/`off`/`no`) to skip MCP
/// registration for latency-sensitive scripting. (#390)
pub(super) fn run_command_mcp_enabled() -> bool {
    jcode_env::var("JCODE_RUN_MCP")
        .ok()
        .map(|value| {
            let value = value.trim().to_ascii_lowercase();
            !matches!(value.as_str(), "0" | "false" | "off" | "no")
        })
        .unwrap_or(true)
}

/// Max time `jcode run` waits for cold-cache MCP servers to register their
/// tools before running the single turn. Override with `JCODE_RUN_MCP_WAIT_MS`
/// (0 disables the wait).
fn run_command_mcp_cold_wait() -> std::time::Duration {
    let ms = jcode_env::var("JCODE_RUN_MCP_WAIT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(5000);
    std::time::Duration::from_millis(ms)
}

/// Returns the set of MCP servers configured for this run that have no usable
/// cached schema yet (cold cache). Advertise-early can only pre-register tools
/// for servers whose schemas are cached, so these are the servers whose tools
/// would otherwise miss the single-turn snapshot.
fn cold_cache_mcp_servers() -> Vec<String> {
    let config = crate::mcp::McpConfig::load();
    let cache = crate::mcp::McpSchemaCache::load();
    uncached_enabled_mcp_servers(&config, &cache)
}

fn uncached_enabled_mcp_servers(
    config: &crate::mcp::McpConfig,
    cache: &crate::mcp::McpSchemaCache,
) -> Vec<String> {
    config
        .servers
        .iter()
        .filter(|(name, cfg)| cfg.is_enabled() && cache.tools_for(name, cfg).is_none())
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(test)]
#[path = "../mcp_startup_tests.rs"]
mod mcp_startup_tests;

/// Bridge the cold-cache gap for `jcode run`: if any configured MCP server has
/// no cached schema, briefly poll the registry until its `mcp__*` tools appear
/// (or the budget elapses) so the single turn's locked tool snapshot includes
/// them. Warm caches return immediately because `cold_cache_mcp_servers` is
/// empty. (#390)
pub(super) async fn wait_for_cold_cache_mcp_tools(registry: &crate::tool::Registry) {
    let cold_servers = cold_cache_mcp_servers();
    if cold_servers.is_empty() {
        return;
    }
    let budget = run_command_mcp_cold_wait();
    if budget.is_zero() {
        return;
    }
    crate::logging::info(&format!(
        "jcode run: waiting up to {}ms for cold-cache MCP server(s) to register tools: {}",
        budget.as_millis(),
        cold_servers.join(", ")
    ));
    let deadline = std::time::Instant::now() + budget;
    loop {
        let covered = cold_servers
            .iter()
            .all(|server| registry.has_mcp_tools_for_server(server));
        if covered {
            crate::logging::info(
                "jcode run: cold-cache MCP server(s) registered tools; proceeding",
            );
            return;
        }
        if std::time::Instant::now() >= deadline {
            crate::logging::warn(
                "jcode run: timed out waiting for cold-cache MCP server(s); \
                 their tools may be missing from this run",
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}
