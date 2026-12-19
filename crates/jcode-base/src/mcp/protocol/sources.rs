// Purpose: Read Codex TOML, Claude global and per-directory JSON, and repository-local MCP files.
// Invariants: Only snapshot Codex when Jcode configuration is absent. Keep Claude sources live and logs free of configuration values.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// └── crates/jcode-base/src/mcp/trust.rs
use super::*;

impl McpConfig {
    /// Import MCP servers from Codex CLI on first run.
    ///
    /// Claude Code configuration is intentionally not imported here. It is a
    /// live source read by `load_for_dir`, so persisting it would make deleted
    /// servers survive in jcode's snapshot and would duplicate inline secrets.
    /// This only runs while ~/.jcode/mcp.json does not exist.
    pub(super) fn import_from_codex_once() {
        let jcode_mcp = match crate::storage::jcode_dir() {
            Ok(dir) => dir.join("mcp.json"),
            Err(_) => return,
        };

        if jcode_mcp.exists() {
            return; // Not first run
        }

        let Ok(codex_config) = crate::storage::user_home_path(".codex/config.toml") else {
            return;
        };
        if !codex_config.exists() {
            return;
        }
        let Ok(imported) = Self::load_from_codex_toml(&codex_config) else {
            return;
        };
        if imported.servers.is_empty() {
            return;
        }

        let server_count = imported.servers.len();
        let environment_value_count = imported
            .servers
            .values()
            .map(|server| server.env.len())
            .sum();
        if let Err(e) = imported.save_to_file(&jcode_mcp) {
            crate::logging::error(&format!("Failed to save imported MCP config: {}", e));
            return;
        }
        crate::logging::info(&Self::codex_import_log_message(
            server_count,
            environment_value_count,
            &jcode_mcp,
        ));
    }

    pub(super) fn codex_import_log_message(
        server_count: usize,
        environment_value_count: usize,
        destination: &std::path::Path,
    ) -> String {
        let environment_note = if environment_value_count == 0 {
            "no configured environment values were copied".to_string()
        } else {
            format!(
                "copied {} configured environment value(s), which may contain secrets",
                environment_value_count
            )
        };
        format!(
            "MCP: One-time imported {} server(s) from Codex CLI (~/.codex/config.toml) into {}; {}. Claude Code MCP configuration remains live and was not copied",
            server_count,
            destination.display(),
            environment_note,
        )
    }

    pub(super) fn live_claude_log_message(server_count: usize, source: &str) -> String {
        format!(
            "MCP: Loaded {} server(s) live from Claude Code ({}); source values were not copied into jcode config",
            server_count, source
        )
    }

    /// Parse MCP servers from Codex CLI's config.toml ([mcp_servers.*] sections)
    fn load_from_codex_toml(path: &std::path::Path) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let table: toml::Table = content.parse()?;

        let mut config = Self::default();
        if let Some(toml::Value::Table(mcp_servers)) = table.get("mcp_servers") {
            for (name, value) in mcp_servers {
                if let toml::Value::Table(server) = value {
                    let command = server
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if command.is_empty() {
                        continue;
                    }
                    let args = server
                        .get("args")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let env = server
                        .get("env")
                        .and_then(|v| v.as_table())
                        .map(|t| {
                            t.iter()
                                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                                .collect()
                        })
                        .unwrap_or_default();
                    let shared = server
                        .get("shared")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    // Codex uses `enabled = false` to keep a server registered
                    // but not started; carrying it over keeps disabled servers
                    // disabled after the one-time import instead of silently
                    // activating them.
                    let enabled = server.get("enabled").and_then(|v| v.as_bool());
                    config.servers.insert(
                        name.clone(),
                        McpServerConfig {
                            command,
                            args,
                            env,
                            shared,
                            transport: None,
                            url: None,
                            headers: std::collections::HashMap::new(),
                            enabled,
                            disabled: None,
                            timeout_secs: None,
                            oauth: None,
                        },
                    );
                }
            }
        }
        Ok(config)
    }

    /// Parse MCP servers from Claude Code's `~/.claude.json`.
    ///
    /// Claude Code stores a global set under the top-level `mcpServers` key, and
    /// per-project sets under `projects.<abs_path>.mcpServers`. We merge the
    /// global set first, then overlay the entry for `cwd` (if any) so a
    /// project-specific server wins for the active directory.
    pub(super) fn load_claude_json(path: &std::path::Path, cwd: Option<&std::path::Path>) -> Self {
        let mut config = Self::default();
        let Ok(content) = std::fs::read_to_string(path) else {
            return config;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) else {
            return config;
        };

        // Global servers under top-level `mcpServers`.
        if let Some(map) = value.get("mcpServers")
            && let Ok(servers) = serde_json::from_value::<
                std::collections::HashMap<String, McpServerConfig>,
            >(map.clone())
        {
            config.servers.extend(servers);
        }

        // Per-project servers under `projects.<abs_path>.mcpServers`.
        if let (Some(cwd), Some(projects)) =
            (cwd, value.get("projects").and_then(|p| p.as_object()))
        {
            let cwd_str = cwd.to_string_lossy();
            if let Some(project) = projects.get(cwd_str.as_ref())
                && let Some(map) = project.get("mcpServers")
                && let Ok(servers) = serde_json::from_value::<
                    std::collections::HashMap<String, McpServerConfig>,
                >(map.clone())
            {
                // Claude Code's "local" scope: private to you in this project.
                config.merge_tracked(
                    Self {
                        servers,
                        ..Self::default()
                    },
                    LOCAL_CLAUDE_SOURCE,
                );
            }
        }

        config
    }

    /// Load project-local MCP config files from `project_root`, in override
    /// order: `.jcode/mcp.json`, then `.mcp.json` (Claude Code project config),
    /// then `.claude/mcp.json` (legacy compatibility). Later files override
    /// same-named servers from earlier ones.
    pub(in crate::mcp) fn load_project_locals(project_root: &std::path::Path) -> Self {
        let mut merged = Self::default();
        for relative in PROJECT_MCP_FILES {
            let path = project_root.join(relative);
            if path.exists()
                && let Ok(config) = Self::load_from_file(&path)
            {
                merged.merge_tracked(config, relative);
            }
        }
        merged
    }
}
