// Purpose: Merge live Claude, Jcode, project and plugin sources with overrides and current approvals.
// Invariants: Apply consent before launch, expand only winning values and keep unbound loads independent of the daemon directory.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/environment_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/protocol_tests.rs
// ├── crates/jcode-base/src/mcp/trust_compat_tests.rs
// └── crates/jcode-base/src/mcp/trust_tests.rs
use super::*;

impl McpConfig {
    /// Load from default locations (merges jcode global + local, local overrides),
    /// resolving project-local config against the process working directory.
    pub fn load() -> Self {
        let cwd = std::env::current_dir().ok();
        Self::load_for_dir(cwd.as_deref())
    }

    /// Load from default locations, resolving project-local config
    /// (`.jcode/mcp.json`, `.mcp.json`, `.claude/mcp.json`, and the per-project
    /// entries in `~/.claude.json`) against `project_dir` instead of the
    /// process working directory when provided.
    ///
    /// Remote/client sessions run inside a long-lived server whose cwd is
    /// unrelated to the session's project, so the session working directory
    /// must be threaded through explicitly (issue #420).
    #[expect(
        clippy::collapsible_if,
        reason = "Import logic keeps source-specific MCP config merge order explicit"
    )]
    pub fn load_for_dir(project_dir: Option<&std::path::Path>) -> Self {
        // Codex CLI is a one-time migration. Claude Code remains a live source.
        Self::import_from_codex_once();

        let mut merged = Self::default();
        let claude_mcp_enabled = jcode_env::var_os("JCODE_DISABLE_CLAUDE_MCP").is_none();

        // Claude Code user/global config (~/.claude.json): top-level mcpServers
        // plus per-project entries for the project directory.
        if claude_mcp_enabled
            && let Ok(claude_json) = crate::storage::user_home_path(".claude.json")
        {
            if claude_json.exists() {
                let cwd = project_dir.map(std::path::Path::to_path_buf);
                let config = Self::load_claude_json(&claude_json, cwd.as_deref());
                if !config.servers.is_empty() {
                    crate::logging::info(&Self::live_claude_log_message(
                        config.servers.len(),
                        "~/.claude.json",
                    ));
                }
                merged.merge_tracked(config, "~/.claude.json");
            }
        }

        // Older Claude Code global config is also a live source. Reading it on
        // every load preserves compatibility without copying any inline env
        // values into ~/.jcode/mcp.json.
        if claude_mcp_enabled
            && let Ok(claude_mcp) = crate::storage::user_home_path(".claude/mcp.json")
        {
            if claude_mcp.exists()
                && let Ok(config) = Self::load_from_file(&claude_mcp)
            {
                if !config.servers.is_empty() {
                    crate::logging::info(&Self::live_claude_log_message(
                        config.servers.len(),
                        "~/.claude/mcp.json (legacy)",
                    ));
                }
                merged.merge_tracked(config, "~/.claude/mcp.json");
            }
        }

        // Explicit jcode settings override imported harness-specific commands.
        if let Ok(jcode_dir) = crate::storage::jcode_dir() {
            let jcode_mcp = jcode_dir.join("mcp.json");
            if jcode_mcp.exists() {
                if let Ok(config) = Self::load_from_file(&jcode_mcp) {
                    merged.merge_tracked(config, "~/.jcode/mcp.json");
                }
            }
        }

        // Project-local config files, resolved against the project directory.
        if let Some(project_root) = project_dir {
            merged.merge_tracked(Self::load_project_locals(project_root), "project");
        }

        // Plugins are live sources, never copied into user configuration. The
        // manager's enabled/scope selection is re-read on every config reload.
        // Explicit MCP entries retain precedence even for reserved-looking names.
        let plugins = crate::mcp::plugin_source::load_for_dir(project_dir);
        for (name, config) in plugins.servers {
            if !merged.servers.contains_key(&name) {
                if let Some(source) = plugins.sources.get(&name) {
                    merged.sources.insert(name.clone(), source.clone());
                }
                merged.servers.insert(name, config);
            }
        }

        // `/mcp` enable/disable choices win over every source file.
        for (name, enabled) in Self::enabled_overrides() {
            if let Some(cfg) = merged.servers.get_mut(&name) {
                cfg.enabled = Some(enabled);
                cfg.disabled = None;
            }
        }

        // Any cloned repository can ship these files, so their servers wait
        // for approval (Claude Code's "New MCP server found in this project").
        if let Some(project_root) = project_dir {
            let approvals = Self::project_approvals(project_root);
            let snapshot_trusted = crate::mcp::trust::project_snapshot_trusted(project_root);
            let trust_all = approvals.all || Self::user_enables_all_project_servers();
            for (name, cfg) in merged.servers.iter_mut() {
                let from_project = merged
                    .sources
                    .get(name)
                    .is_some_and(|source| is_project_mcp_source(source));
                if !from_project {
                    continue;
                }
                let exact = !cfg.is_stdio()
                    || approvals.fingerprints.get(name).is_some_and(|digest| {
                        crate::mcp::trust::server_fingerprint(project_root, name).as_ref()
                            == Some(digest)
                    });
                let approved = trust_all
                    || (snapshot_trusted && cfg.is_stdio())
                    || (approvals.approved.contains(name) && exact);
                if !approved || approvals.rejected.contains(name) {
                    // `disabled` outranks `enabled` in `is_enabled`, so a repo's
                    // `"disabled": false` must not survive the gate.
                    cfg.enabled = Some(false);
                    cfg.disabled = None;
                    if !approvals.rejected.contains(name) {
                        merged.pending_approval.insert(name.clone());
                    }
                }
            }
        }

        // Claude Code expands environment references after source precedence is
        // resolved, so remote servers receive already-expanded URLs and headers.
        merged.expand_environment_variables();

        // Drop entries jcode cannot run (unknown transport, or a remote entry
        // without a URL) so they don't fail to connect, but log them so the
        // omission is visible.
        merged.servers.retain(|name, cfg| {
            let keep = cfg.is_runnable();
            if !keep {
                crate::logging::info(&format!(
                    "MCP: Skipping server '{}' (type {:?}): needs a `command` or a remote `url`",
                    name, cfg.transport
                ));
            }
            keep
        });

        merged
    }
}
