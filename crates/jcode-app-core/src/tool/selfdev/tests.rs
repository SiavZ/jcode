// Purpose: Prepare isolated repository and request fixtures and check archival, reload recovery and action schemas.
// Invariants: Restore environment variables on drop and keep active requests out of terminal history pruning.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reconcile_bootstrap_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_timeout_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/repo_resolver_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/reconciliation.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/session_actions.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests_additional_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/working_dir_resolver_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reconcile_bootstrap_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_timeout_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/repo_resolver_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/reconciliation.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/session_actions.rs
// └── crates/jcode-app-core/src/tool/selfdev/working_dir_resolver_tests.rs
use super::*;
use crate::bus::BackgroundTaskStatus;
use std::ffi::OsStr;

struct EnvVarGuard {
    key: &'static str,
    original: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<OsStr>) -> Self {
        let original = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, original }
    }

    fn remove(key: &'static str) -> Self {
        let original = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, original }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.original {
            Some(value) => crate::env::set_var(self.key, value),
            None => crate::env::remove_var(self.key),
        }
    }
}

fn create_test_context(session_id: &str, working_dir: Option<std::path::PathBuf>) -> ToolContext {
    ToolContext {
        session_id: session_id.to_string(),
        message_id: "test-message".to_string(),
        tool_call_id: "test-tool-call".to_string(),
        working_dir,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

fn create_repo_fixture() -> tempfile::TempDir {
    let temp = tempfile::TempDir::new().expect("temp repo");
    std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"jcode\"\nversion = \"0.1.0\"\n",
    )
    .expect("cargo toml");
    temp
}

fn test_source_state(repo_dir: &std::path::Path) -> build::SourceState {
    build::SourceState {
        repo_scope: "test-repo-scope".to_string(),
        worktree_scope: build::worktree_scope_key(repo_dir)
            .unwrap_or_else(|_| "test-worktree".to_string()),
        short_hash: "test-build".to_string(),
        full_hash: "test-build-full".to_string(),
        dirty: true,
        fingerprint: "test-fingerprint".to_string(),
        version_label: "test-build".to_string(),
        changed_paths: 0,
    }
}

fn request_fixture(
    request_id: &str,
    state: BuildRequestState,
    requested_at: String,
) -> BuildRequest {
    let source = test_source_state(std::path::Path::new("/tmp/jcode"));
    BuildRequest {
        request_id: request_id.to_string(),
        background_task_id: None,
        session_id: "session-history-test".to_string(),
        session_short_name: None,
        session_title: None,
        release_notes: None,
        reason: request_id.to_string(),
        repo_dir: "/tmp/jcode".to_string(),
        repo_scope: source.repo_scope.clone(),
        worktree_scope: source.worktree_scope.clone(),
        command: "cargo test -p jcode-base".to_string(),
        requested_at,
        started_at: None,
        completed_at: None,
        state,
        version: None,
        dedupe_key: None,
        requested_source: Some(source),
        built_source: None,
        published_version: None,
        previous_current_version: None,
        last_progress: None,
        validated: false,
        error: None,
        output_file: None,
        status_file: None,
        attached_to_request_id: None,
    }
}

#[test]
fn terminal_request_history_is_archived_without_touching_active_requests() {
    // One shared env lock only: `lock_test_env` is a plain non-reentrant mutex,
    // so taking a second env guard here would self-deadlock (issue #593).
    let _storage_guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp jcode home");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _limit = EnvVarGuard::set("JCODE_SELFDEV_REQUEST_HISTORY_LIMIT", "2");

    let base = Utc::now() - chrono::Duration::minutes(10);
    for index in 0..4 {
        request_fixture(
            &format!("terminal-{index}"),
            BuildRequestState::Completed,
            (base + chrono::Duration::minutes(index)).to_rfc3339(),
        )
        .save()
        .expect("save terminal request");
    }
    request_fixture(
        "active-request",
        BuildRequestState::Queued,
        Utc::now().to_rfc3339(),
    )
    .save()
    .expect("save active request");

    let live = BuildRequest::load_all().expect("load live requests");
    let live_ids = live
        .iter()
        .map(|request| request.request_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(live.len(), 3);
    assert!(live_ids.contains("terminal-2"));
    assert!(live_ids.contains("terminal-3"));
    assert!(live_ids.contains("active-request"));

    let archive = BuildRequest::requests_dir()
        .expect("requests dir")
        .join("archive");
    assert!(archive.join("terminal-0.json").exists());
    assert!(archive.join("terminal-1.json").exists());
}

async fn wait_for_task_completion(task_id: &str) -> background::TaskStatusFile {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(status) = background::global().status(task_id).await
            && status.status != BackgroundTaskStatus::Running
        {
            return status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for background task {}",
            task_id
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[test]
fn test_reload_context_serialization() {
    // Create test context with task info
    let ctx = ReloadContext {
        task_context: Some("Testing the reload feature".to_string()),
        version_before: "v0.1.100".to_string(),
        version_after: "abc1234".to_string(),
        session_id: "test-session-123".to_string(),
        timestamp: "2025-01-20T00:00:00Z".to_string(),
    };

    // Serialize and deserialize
    let json = serde_json::to_string(&ctx).unwrap();
    let loaded: ReloadContext = serde_json::from_str(&json).unwrap();

    assert_eq!(
        loaded.task_context,
        Some("Testing the reload feature".to_string())
    );
    assert_eq!(loaded.version_before, "v0.1.100");
    assert_eq!(loaded.version_after, "abc1234");
    assert_eq!(loaded.session_id, "test-session-123");
}

#[test]
fn test_reload_context_path() {
    // Just verify the session-scoped path function works
    let path = ReloadContext::path_for_session("test-session-123");
    assert!(path.is_ok());
    let path = path.unwrap();
    let path_str = path.to_string_lossy();
    assert!(path_str.contains("reload-context-test-session-123.json"));
}

#[test]
fn test_reload_context_save_and_load_for_session_uses_session_scoped_file() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let ctx = ReloadContext {
        task_context: Some("Testing scoped reload context".to_string()),
        version_before: "v0.1.100".to_string(),
        version_after: "abc1234".to_string(),
        session_id: "test-session-123".to_string(),
        timestamp: "2025-01-20T00:00:00Z".to_string(),
    };

    ctx.save().expect("save reload context");

    let path = ReloadContext::path_for_session("test-session-123").expect("context path");
    assert!(
        path.exists(),
        "session-scoped reload context file should exist"
    );

    let peeked = ReloadContext::peek_for_session("test-session-123")
        .expect("peek should succeed")
        .expect("context should exist");
    assert_eq!(peeked.session_id, "test-session-123");

    let loaded = ReloadContext::load_for_session("test-session-123")
        .expect("load should succeed")
        .expect("context should exist");
    assert_eq!(loaded.session_id, "test-session-123");
    assert!(
        !path.exists(),
        "load_for_session should consume the context file"
    );
}

#[test]
fn test_recovery_directive_prefers_reload_context_when_present() {
    let ctx = ReloadContext {
        task_context: Some("Resume a self-dev reload".to_string()),
        version_before: "old-build".to_string(),
        version_after: "new-build".to_string(),
        session_id: "session-123".to_string(),
        timestamp: "2026-04-19T00:00:00Z".to_string(),
    };

    let directive = ReloadContext::recovery_directive(
        Some(&ctx),
        true,
        "\nPersisted background task(s) detected.",
        Some(12),
    )
    .expect("directive should exist");

    assert_eq!(
        directive.reconnect_notice.as_deref(),
        Some("Reloaded with build new-build")
    );
    assert!(
        directive
            .continuation_message
            .starts_with("Reload complete. Resuming your task.\n\n")
    );
    assert!(
        directive
            .continuation_message
            .contains("Build: old-build → new-build.")
    );
    assert!(
        directive
            .continuation_message
            .contains("check whether it already completed or is still running")
    );
    assert!(
        directive
            .continuation_message
            .contains("unless genuinely blocked")
    );
    assert!(
        directive
            .continuation_message
            .contains("Persisted background task(s)")
    );
    assert!(
        directive
            .continuation_message
            .contains("Session restored with 12 turns")
    );
}

#[test]
fn test_recovery_directive_uses_interrupted_message_without_reload_context() {
    let directive = ReloadContext::recovery_directive(None, true, "", None)
        .expect("interrupted sessions should get a directive");

    assert!(directive.reconnect_notice.is_none());
    assert!(
        directive
            .continuation_message
            .contains("interrupted by a server reload while a tool was running")
    );
}

#[test]
fn test_recovery_directive_returns_none_when_no_reload_recovery_needed() {
    assert!(ReloadContext::recovery_directive(None, false, "", None).is_none());
}

#[path = "reload_manifest_tests.rs"]
mod reload_manifest;

#[path = "reload_timeout_tests.rs"]
mod reload_timeout;

#[test]
fn schema_only_advertises_core_selfdev_fields() {
    // Standard self-dev schema exposes fast build/reload/UI-diff surface without
    // redundant on-ramp/test/socket actions or maintainer-only release fields.
    let schema = SelfDevTool::schema_for_mode(true, false);
    let props = schema["properties"]
        .as_object()
        .expect("selfdev schema should have properties");

    assert!(props.contains_key("action"));
    assert!(props.contains_key("context"));
    assert!(props.contains_key("reason"));
    assert!(props.contains_key("target"));
    assert!(props.contains_key("request_id"));
    assert!(props.contains_key("task_id"));
    assert!(!props.contains_key("prompt"));
    assert!(!props.contains_key("command"));
    assert!(!props.contains_key("release_notes"));
    assert!(!props.contains_key("attach_to_discord"));
    assert!(!props.contains_key("notify"));
    assert!(!props.contains_key("wake"));

    let actions: Vec<&str> = schema["properties"]["action"]["enum"]
        .as_array()
        .expect("action enum")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    for expected in [
        "build-reload",
        "build",
        "cancel-build",
        "reload",
        "reload-bridge",
        "status",
        "screenshot",
        "before-after",
    ] {
        assert!(actions.contains(&expected), "missing action {expected}");
    }
    for removed in [
        "enter",
        "setup",
        "find-config",
        "test",
        "socket-info",
        "socket-help",
        "logs",
    ] {
        assert!(
            !actions.contains(&removed),
            "standard selfdev schema should not expose {removed}"
        );
    }

    // Maintainer mode adds release_notes, attach_to_discord, and logs.
    let maintainer_schema = SelfDevTool::schema_for_mode(true, true);
    let maintainer_props = maintainer_schema["properties"]
        .as_object()
        .expect("maintainer schema should have properties");
    assert!(maintainer_props.contains_key("release_notes"));
    assert!(maintainer_props.contains_key("attach_to_discord"));
    let maintainer_actions: Vec<&str> = maintainer_schema["properties"]["action"]["enum"]
        .as_array()
        .expect("maintainer action enum")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(maintainer_actions.contains(&"logs"));
}

#[test]
fn non_selfdev_schema_only_exposes_onramp_actions() {
    // The default schema (what a regular session advertises) is the on-ramp
    // surface: no build/test/socket actions, only enter/setup/reload/status/
    // find-config.
    let default_schema = SelfDevTool::new().parameters_schema();
    let onramp_schema = SelfDevTool::schema_for(false);
    assert_eq!(default_schema, onramp_schema);

    let props = onramp_schema["properties"]
        .as_object()
        .expect("schema properties");
    assert!(props.contains_key("action"));
    assert!(props.contains_key("prompt"));
    // Build/test-only fields are hidden outside self-dev mode.
    assert!(!props.contains_key("reason"));
    assert!(!props.contains_key("target"));
    assert!(!props.contains_key("command"));
    assert!(!props.contains_key("request_id"));
    assert!(!props.contains_key("task_id"));

    let actions: Vec<&str> = onramp_schema["properties"]["action"]["enum"]
        .as_array()
        .expect("action enum")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let mut sorted = actions.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        vec!["enter", "find-config", "reload", "setup", "status"]
    );
    for hidden in [
        "build",
        "build-reload",
        "test",
        "cancel-build",
        "socket-info",
        "socket-help",
    ] {
        assert!(
            !actions.contains(&hidden),
            "on-ramp schema should not expose {hidden}"
        );
    }
}

#[path = "working_dir_resolver_tests.rs"]
mod working_dir_resolver;

mod builds;
mod reconciliation;
mod session_actions;

#[path = "reconcile_bootstrap_tests.rs"]
mod reconcile_bootstrap;

#[path = "repo_resolver_tests.rs"]
mod repo_resolver;

#[path = "tests_additional_tests.rs"]
mod additional_build_lock_is_removed_on_drop_and_can_be_reacquired;
