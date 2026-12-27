// Purpose: Exercise queued rollback identity, replaced build rejection and synthetic reload behavior.
// Invariants: Preserve the manifest for synthetic reloads with or without a home override.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn queued_reload_keeps_original_rollback_target_and_rejects_replaced_build() {
    let _guard = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let mut request = request_fixture(
        "reload",
        BuildRequestState::Completed,
        Utc::now().to_rfc3339(),
    );
    let source = request.requested_source.clone().unwrap();
    let binary = home.path().join("binary");
    let _lock = jcode_build_support::acquire_build_store_lock().unwrap();
    let publish = |bytes: &[u8]| {
        std::fs::write(&binary, bytes).unwrap();
        let (version, _) =
            jcode_build_support::install_local_binary(&binary, &source.version_label).unwrap();
        build::update_current_symlink(&version).unwrap();
        version
    };
    let previous = publish(b"old");
    let version = publish(b"new");
    request.previous_current_version = Some(previous.clone());
    request.published_version = Some(version.clone());
    request.built_source = Some(source.clone());
    request.validated = true;
    assert_eq!(
        request.reload_target(&source).unwrap(),
        (version, Some(previous))
    );
    let replacement = publish(b"other profile");
    assert!(request.reload_target(&source).is_err());
    assert_eq!(build::read_current_version().unwrap(), Some(replacement));
}

// HOME is always disposable before removing JCODE_HOME. Never probe the real
// production home, including when testing the missing-override regression.
async fn synthetic_reload_preserves_manifest(override_home: bool, mode: ToolExecutionMode) {
    let _storage_guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("HOME", home.path());
    let isolated = home.path().join("isolated");
    let _jcode_home = if override_home {
        EnvVarGuard::set("JCODE_HOME", &isolated)
    } else {
        EnvVarGuard::remove("JCODE_HOME")
    };
    let _test = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let expected = if override_home {
        isolated
    } else {
        home.path().join(".jcode")
    };
    assert_eq!(storage::jcode_dir().unwrap(), expected);
    let manifest = expected.join("builds/manifest.json");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let original = br#"{"stable":"real-build","canary":"real-canary","canary_status":"testing","pending_activation":{"session_id":"synthetic-manifest-regression","new_version":"real-pending","requested_at":"2026-10-29T00:00:00Z"}}"#;
    std::fs::write(&manifest, original).unwrap();
    let repo = create_repo_fixture();
    let mut rx = server::subscribe_reload_signal_for_tests();
    let acker = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            if let Some(signal) = rx.borrow_and_update().clone() {
                server::acknowledge_reload_signal(&signal);
            }
        }
    });
    let result = SelfDevTool::new()
        .do_reload(
            None,
            "synthetic-manifest-regression",
            mode,
            Some(repo.path()),
            None,
        )
        .await;
    acker.abort();
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), original);
    let ctx = ReloadContext::peek_for_session("synthetic-manifest-regression")
        .unwrap()
        .unwrap();
    assert_eq!(ctx.version_after, "test-reload-hash");

    // An absent manifest must stay absent, not just retain existing state.
    std::fs::remove_file(&manifest).unwrap();
    let _timeout = EnvVarGuard::set("JCODE_SELFDEV_RELOAD_TIMEOUT_SECS", "1");
    let error = SelfDevTool::new()
        .do_reload(
            None,
            "synthetic-manifest-regression",
            mode,
            Some(repo.path()),
            None,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Timed out waiting"), "{error}");
    assert!(!manifest.exists());

    // A context-save failure must not roll back an unrelated real activation,
    // even if its session id happens to match the synthetic reload.
    std::fs::write(&manifest, original).unwrap();
    let context_path = ReloadContext::path_for_session("synthetic-manifest-regression").unwrap();
    std::fs::remove_file(&context_path).unwrap();
    std::fs::create_dir(&context_path).unwrap();
    assert!(
        SelfDevTool::new()
            .do_reload(
                None,
                "synthetic-manifest-regression",
                mode,
                Some(repo.path()),
                None,
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&manifest).unwrap(), original);
}

/// The server acknowledges a refusal too. Nothing restarts then, so the tool
/// must fail and leave no note that reports a finished reload later.
#[tokio::test]
async fn a_refused_reload_fails_the_tool_and_leaves_no_context() {
    let _storage_guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_DIR", home.path());
    let _test = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();
    for mode in [ToolExecutionMode::Direct, ToolExecutionMode::AgentTurn] {
        let mut rx = server::subscribe_reload_signal_for_tests();
        rx.borrow_and_update();
        let refuser = tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                if let Some(signal) = rx.borrow_and_update().clone() {
                    server::write_reload_state(
                        &signal.request_id,
                        &signal.hash,
                        server::ReloadPhase::Failed,
                        Some("the build cannot be started".into()),
                    );
                    server::acknowledge_reload_signal(&signal);
                }
            }
        });
        let result = SelfDevTool::new()
            .do_reload(None, "refused-reload", mode, Some(repo.path()), None)
            .await;
        refuser.abort();
        let error = result.expect_err("a refused reload is no success");
        // The text of a timeout quotes the same reason.
        assert_eq!(
            error.to_string(),
            "The server goes on without a reload: the build cannot be started"
        );
        assert!(
            ReloadContext::peek_for_session("refused-reload")
                .unwrap()
                .is_none()
        );
    }
}

// jcode_env::home_dir honors HOME on Unix. Windows may resolve its known-folder
// profile independently, so do not remove JCODE_HOME in that environment.
#[cfg(unix)]
#[tokio::test]
async fn synthetic_reload_without_jcode_home_preserves_manifest() {
    synthetic_reload_preserves_manifest(false, ToolExecutionMode::Direct).await;
}

#[tokio::test]
async fn synthetic_reload_with_jcode_home_preserves_manifest() {
    synthetic_reload_preserves_manifest(true, ToolExecutionMode::AgentTurn).await;
}
