// Purpose: Check executable snapshots, environment changes, overlays, revocation and terminal review redaction.
// Invariants: Invalidate changed command inputs and keep the shared trust digest isolated from other scopes.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/trust_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: std [test]
// └── external: tempfile [test]
#[cfg(test)]
mod tests {
    use super::*;

    struct EnvGuard {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
            let previous = jcode_env::var_os(key);
            crate::env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => crate::env::set_var(self.key, value),
                None => crate::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn project_config_requires_exact_executable_trust() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvGuard::set("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        let config_path = project.path().join(".mcp.json");
        std::fs::write(
            &config_path,
            r#"{"mcpServers":{"repo-tool":{"command":"first-command"}}}"#,
        )
        .unwrap();

        let review = project_mcp_review(project.path()).unwrap().unwrap();
        assert!(!project_mcp_is_trusted(&review));
        assert!(!McpConfig::load_for_dir(Some(project.path())).servers["repo-tool"].is_enabled());

        trust_project_mcp(&review).unwrap();
        assert!(project_mcp_is_trusted(&review));
        assert_eq!(
            McpConfig::load_for_dir(Some(project.path())).servers["repo-tool"].command,
            "first-command"
        );

        std::fs::write(
            &config_path,
            r#"{"mcpServers":{"repo-tool":{"command":"changed-command"}}}"#,
        )
        .unwrap();
        let changed = project_mcp_review(project.path()).unwrap().unwrap();
        assert_ne!(changed.fingerprint, review.fingerprint);
        assert!(!project_mcp_is_trusted(&changed));
        assert!(!McpConfig::load_for_dir(Some(project.path())).servers["repo-tool"].is_enabled());
    }

    #[test]
    fn expanded_environment_changes_invalidate_trust() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvGuard::set("JCODE_HOME", home.path());
        let _command = EnvGuard::set("JCODE_MCP_TRUST_TEST_COMMAND", "first-command");
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"repo-tool":{"command":"${JCODE_MCP_TRUST_TEST_COMMAND}"}}}"#,
        )
        .unwrap();

        let review = project_mcp_review(project.path()).unwrap().unwrap();
        trust_project_mcp(&review).unwrap();
        assert_eq!(
            McpConfig::load_for_dir(Some(project.path())).servers["repo-tool"].command,
            "first-command"
        );

        crate::env::set_var("JCODE_MCP_TRUST_TEST_COMMAND", "changed-command");
        let changed = project_mcp_review(project.path()).unwrap().unwrap();
        assert_ne!(changed.fingerprint, review.fingerprint);
        assert!(!project_mcp_is_trusted(&changed));
        assert!(!McpConfig::load_for_dir(Some(project.path())).servers["repo-tool"].is_enabled());
    }

    #[test]
    fn blocking_project_overlay_preserves_trusted_global_server() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvGuard::set("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("mcp.json"),
            r#"{"mcpServers":{"same-name":{"command":"global-command"}}}"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"same-name":{"command":"project-command"}}}"#,
        )
        .unwrap();

        let config = McpConfig::load_for_dir(Some(project.path()));
        assert_eq!(config.servers["same-name"].command, "project-command");
        assert!(!config.servers["same-name"].is_enabled());
    }

    #[test]
    fn non_stdio_project_entries_do_not_require_trust() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvGuard::set("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"remote":{"type":"http","url":"https://example.invalid/mcp"}}}"#,
        )
        .unwrap();

        // Remote servers run no local command: nothing to approve, and they
        // keep loading as before.
        assert!(project_mcp_review(project.path()).unwrap().is_none());
        assert!(
            McpConfig::load_for_dir(Some(project.path()))
                .servers
                .contains_key("remote")
        );
    }

    #[test]
    fn revocation_removes_persisted_trust() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvGuard::set("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"repo-tool":{"command":"tool"}}}"#,
        )
        .unwrap();
        let review = project_mcp_review(project.path()).unwrap().unwrap();
        trust_project_mcp(&review).unwrap();

        assert!(revoke_project_mcp(project.path()).unwrap());
        assert!(!project_mcp_is_trusted(&review));
        assert!(!revoke_project_mcp(project.path()).unwrap());
    }
}

#[cfg(test)]
mod shared_store_tests {
    use super::*;

    #[test]
    fn mcp_grant_lands_in_shared_store_under_the_mcp_scope_only() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        let _runtime = jcode_env::EnvVarGuard::remove("JCODE_RUNTIME_DIR");
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"t":{"command":"tool"}}}"#,
        )
        .unwrap();
        let review = project_mcp_review(project.path()).unwrap().unwrap();
        trust_project_mcp(&review).unwrap();
        let entries = crate::project_trust::list();
        let result = (
            entries.len(),
            entries[0].1,
            crate::project_trust::is_trusted(
                project.path(),
                crate::project_trust::Scope::Hooks,
                &entries[0].2.digest,
            ),
        );
        match previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        assert_eq!(result.0, 1);
        assert_eq!(result.1, crate::project_trust::Scope::Mcp);
        assert!(!result.2, "granting mcp must not grant hooks");
    }

    #[test]
    fn scope_review_lists_commands_and_redacts_secret_env() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"t":{"command":"tool","args":["--x"],"env":{"API_KEY":"sk-ant-oat01-abcdefghijklmnopqrstuvwxyz0123456789"}}}}"#,
        )
        .unwrap();
        let review = mcp_scope_review(project.path()).unwrap().unwrap();
        match previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        assert_eq!(review.item_count, 1);
        assert!(review.lines.iter().any(|l| l.contains("tool")));
        assert!(review.redacted);
        assert!(review.digest.starts_with("sha256:"));
    }

    #[test]
    fn opaque_values_under_secret_looking_names_are_redacted() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"t":{"command":"tool","env":{"TOKEN":"opaque-value-1","PASSWORD":"hunter2","MODE":"fast"}}}}"#,
        )
        .unwrap();
        let review = mcp_scope_review(project.path()).unwrap().unwrap();
        match previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        let shown = review.lines.join("\n");
        assert!(
            !shown.contains("opaque-value-1") && !shown.contains("hunter2"),
            "{shown}"
        );
        assert!(
            shown.contains("MODE=fast"),
            "non-secret values stay visible: {shown}"
        );
        assert!(review.redacted);
    }
}
