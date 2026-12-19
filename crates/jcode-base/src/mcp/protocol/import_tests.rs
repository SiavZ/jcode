// Purpose: Compare Codex first-run import with live Claude settings across reloads, deletion and opt-out.
// Invariants: Keep disabled entries disabled and avoid writing a Claude snapshot or logging credential values.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn claude_is_live_while_codex_is_a_one_time_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    let external = home.path().join("external");
    let codex_dir = external.join(".codex");
    std::fs::create_dir_all(&codex_dir).expect("create external config dirs");
    let claude_path = external.join(".claude.json");
    let codex_path = codex_dir.join("config.toml");

    std::fs::write(
        &claude_path,
        r#"{"mcpServers":{"alpha":{"command":"claude-alpha","args":["--first"],"env":{"TOKEN":"claude-inline-secret"}},"beta":{"command":"claude-beta"}}}"#,
    )
    .expect("write Claude config");
    std::fs::write(
        &codex_path,
        r#"[mcp_servers.codex_only]
command = "codex-bin"
args = ["--snapshot"]
env = { TOKEN = "codex-inline-secret" }
"#,
    )
    .expect("write Codex config");

    let result = std::panic::catch_unwind(|| {
        let first = McpConfig::load_for_dir(None);
        assert!(first.servers.contains_key("alpha"));
        assert!(first.servers.contains_key("beta"));
        assert!(first.servers.contains_key("codex_only"));

        let snapshot_path = home.path().join("mcp.json");
        let snapshot = std::fs::read_to_string(&snapshot_path).expect("Codex snapshot");
        assert!(snapshot.contains("codex_only"));
        assert!(snapshot.contains("codex-inline-secret"));
        assert!(!snapshot.contains("alpha"));
        assert!(!snapshot.contains("beta"));
        assert!(!snapshot.contains("claude-inline-secret"));

        std::fs::write(
            &claude_path,
            r#"{"mcpServers":{"alpha":{"command":"claude-alpha","args":["--edited"]}}}"#,
        )
        .expect("edit Claude config");
        std::fs::remove_file(&codex_path).expect("remove Codex source");

        let second = McpConfig::load_for_dir(None);
        assert_eq!(
            second.servers.get("alpha").expect("live alpha").args,
            vec!["--edited"]
        );
        assert!(!second.servers.contains_key("beta"));
        assert!(
            second.servers.contains_key("codex_only"),
            "the one-time Codex snapshot remains authoritative after import"
        );
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("live Claude and snapshot Codex assertions");
}

#[test]
fn codex_import_preserves_enabled_false() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    let codex_dir = home.path().join("external").join(".codex");
    std::fs::create_dir_all(&codex_dir).expect("create codex config dir");
    std::fs::write(
        codex_dir.join("config.toml"),
        r#"[mcp_servers.disabled_one]
command = "disabled-bin"
enabled = false

[mcp_servers.active_one]
command = "active-bin"
"#,
    )
    .expect("write Codex config");

    let result = std::panic::catch_unwind(|| {
        let config = McpConfig::load_for_dir(None);
        let disabled = config
            .servers
            .get("disabled_one")
            .expect("disabled server is still imported");
        assert!(
            !disabled.is_enabled(),
            "enabled = false must survive the import instead of silently activating the server"
        );
        assert!(
            config
                .servers
                .get("active_one")
                .expect("default-enabled server")
                .is_enabled()
        );

        let snapshot =
            std::fs::read_to_string(home.path().join("mcp.json")).expect("Codex snapshot");
        assert!(
            snapshot.contains(r#""enabled": false"#),
            "snapshot should record the disabled state: {snapshot}"
        );
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("codex enabled=false import assertions");
}

#[test]
fn claude_only_config_never_creates_a_jcode_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    let external = home.path().join("external");
    std::fs::create_dir_all(&external).expect("create external config dir");
    std::fs::write(
        external.join(".claude.json"),
        r#"{"mcpServers":{"private":{"command":"claude-bin","env":{"TOKEN":"must-not-be-copied"}}}}"#,
    )
    .expect("write Claude config");

    let result = std::panic::catch_unwind(|| {
        let config = McpConfig::load_for_dir(None);
        assert!(config.servers.contains_key("private"));
        assert!(
            !home.path().join("mcp.json").exists(),
            "a live Claude source must not be persisted into jcode config"
        );
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("Claude no-snapshot assertions");
}

#[test]
fn legacy_claude_config_is_live_and_deletions_do_not_leave_a_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    let legacy_dir = home.path().join("external/.claude");
    std::fs::create_dir_all(&legacy_dir).expect("create legacy Claude config dir");
    let legacy_path = legacy_dir.join("mcp.json");
    std::fs::write(
        &legacy_path,
        r#"{"mcpServers":{"alpha":{"command":"legacy-alpha"},"beta":{"command":"legacy-beta"}}}"#,
    )
    .expect("write legacy Claude config");

    let result = std::panic::catch_unwind(|| {
        let first = McpConfig::load_for_dir(None);
        assert!(first.servers.contains_key("alpha"));
        assert!(first.servers.contains_key("beta"));
        assert!(!home.path().join("mcp.json").exists());

        std::fs::write(
            &legacy_path,
            r#"{"mcpServers":{"alpha":{"command":"legacy-alpha-edited"}}}"#,
        )
        .expect("edit legacy Claude config");

        let second = McpConfig::load_for_dir(None);
        assert_eq!(second.servers["alpha"].command, "legacy-alpha-edited");
        assert!(
            !second.servers.contains_key("beta"),
            "deleting a server from the live legacy source must remove it"
        );
        assert!(
            !home.path().join("mcp.json").exists(),
            "legacy Claude values must never be snapshotted"
        );
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("legacy Claude live-source assertions");
}

#[test]
fn disabling_claude_mcp_skips_both_live_sources_but_preserves_jcode_sources() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let previous_disable = jcode_env::var_os("JCODE_DISABLE_CLAUDE_MCP");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());
    crate::env::set_var("JCODE_DISABLE_CLAUDE_MCP", "1");

    std::fs::write(
        home.path().join("mcp.json"),
        r#"{"mcpServers":{"jcode-global":{"command":"jcode-global"}}}"#,
    )
    .expect("write jcode global config");
    std::fs::create_dir_all(project.path().join(".jcode")).expect("create jcode project dir");
    std::fs::write(
        project.path().join(".jcode/mcp.json"),
        r#"{"mcpServers":{"jcode-project":{"command":"jcode-project"}}}"#,
    )
    .expect("write jcode project config");

    let external = home.path().join("external");
    std::fs::create_dir_all(external.join(".claude")).expect("create Claude config dirs");
    std::fs::write(
        external.join(".claude.json"),
        r#"{"mcpServers":{"claude-current":{"command":"claude-current"}}}"#,
    )
    .expect("write current Claude config");
    std::fs::write(
        external.join(".claude/mcp.json"),
        r#"{"mcpServers":{"claude-legacy":{"command":"claude-legacy"}}}"#,
    )
    .expect("write legacy Claude config");

    let result = std::panic::catch_unwind(|| {
        let config = McpConfig::load_for_dir(Some(project.path()));
        assert!(config.servers.contains_key("jcode-global"));
        assert!(config.servers.contains_key("jcode-project"));
        assert!(!config.servers.contains_key("claude-current"));
        assert!(!config.servers.contains_key("claude-legacy"));
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    if let Some(previous_disable) = previous_disable {
        crate::env::set_var("JCODE_DISABLE_CLAUDE_MCP", previous_disable);
    } else {
        crate::env::remove_var("JCODE_DISABLE_CLAUDE_MCP");
    }
    result.expect("Claude MCP opt-out assertions");
}

#[test]
fn mcp_source_logs_explain_provenance_without_config_values() {
    let live = McpConfig::live_claude_log_message(2, "~/.claude.json");
    assert!(live.contains("Loaded 2 server(s) live from Claude Code (~/.claude.json)"));
    assert!(live.contains("source values were not copied"));

    let imported =
        McpConfig::codex_import_log_message(1, 2, std::path::Path::new("/sandbox/.jcode/mcp.json"));
    assert!(imported.contains("One-time imported 1 server(s) from Codex CLI"));
    assert!(imported.contains("/sandbox/.jcode/mcp.json"));
    assert!(imported.contains("2 configured environment value(s)"));
    assert!(imported.contains("may contain secrets"));
    assert!(imported.contains("Claude Code MCP configuration remains live and was not copied"));
    assert!(!imported.contains("TOKEN"));
    assert!(!imported.contains("inline-secret"));
}
