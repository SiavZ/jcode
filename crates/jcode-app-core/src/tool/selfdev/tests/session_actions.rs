// Purpose: Check reload acknowledgement, self-dev session entry with and without a parent, reload upgrade in place, self-dev gating, find-config and setup reports.
// Invariants: Entering self-dev copies the parent transcript, compaction and model settings when the parent exists and starts fresh otherwise, and gated actions return guidance in normal sessions.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/tests/session_actions.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn do_reload_returns_after_ack_in_direct_mode() {
    // The channel keeps one answer for the whole process.
    let _storage_guard = crate::storage::lock_test_env();
    let request_id = server::send_reload_signal("direct-hash".to_string(), None, true);
    let waiter = tokio::spawn({
        let request_id = request_id.clone();
        async move { server::wait_for_reload_ack(&request_id, std::time::Duration::from_secs(1)).await }
    });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    server::acknowledge_reload_signal(&crate::server::ReloadSignal {
        hash: "direct-hash".to_string(),
        triggering_session: None,
        prefer_selfdev_binary: true,
        request_id: "ignored".to_string(),
    });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    server::acknowledge_reload_signal(&crate::server::ReloadSignal {
        hash: "direct-hash".to_string(),
        triggering_session: None,
        prefer_selfdev_binary: true,
        request_id,
    });

    let ack = waiter
        .await
        .expect("waiter task should complete")
        .expect("ack should be received");
    assert_eq!(ack.hash, "direct-hash");
}

#[tokio::test]
async fn enter_creates_selfdev_session_in_test_mode() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut parent = session::Session::create(None, Some("Origin Session".to_string()));
    parent.working_dir = Some("/tmp/origin-project".to_string());
    parent.model = Some("gpt-test".to_string());
    parent.provider_key = Some("openai".to_string());
    parent.subagent_model = Some("gpt-subagent".to_string());
    parent.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: "hello from parent".to_string(),
            cache_control: None,
        }],
    );
    parent.compaction = Some(
        session::StoredCompactionState {
            summary_text: "summary".to_string(),
            openai_encrypted_content: None,
            covers_up_to_turn: 1,
            original_turn_count: 1,
            compacted_count: 1,
        }
        .into(),
    );
    parent.record_replay_display_message("system", None, "remember this context");
    parent.save().expect("save parent session");

    let tool = SelfDevTool::new();
    let ctx = create_test_context(&parent.id, Some(repo.path().to_path_buf()));
    let output = tool
        .execute(
            json!({"action": "enter", "prompt": "Work on jcode itself"}),
            ctx,
        )
        .await
        .expect("selfdev enter should succeed in test mode");

    assert!(output.output.contains("Created self-dev session"));
    assert!(
        output
            .output
            .contains("Test mode skipped launching a new terminal")
    );
    assert!(
        output.output.contains("Seed prompt captured"),
        "test-mode enter should still report captured prompt"
    );

    let metadata = output.metadata.expect("metadata");
    let session_id = metadata["session_id"]
        .as_str()
        .expect("session id metadata");
    assert_eq!(metadata["inherited_context"].as_bool(), Some(true));
    let session = session::Session::load(session_id).expect("load spawned session");
    assert!(
        session.is_canary,
        "spawned session should be canary/self-dev"
    );
    assert_eq!(session.testing_build.as_deref(), Some("self-dev"));
    assert_eq!(
        session.working_dir.as_deref(),
        Some(repo.path().to_string_lossy().as_ref())
    );
    assert_eq!(session.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(session.messages.len(), parent.messages.len());
    assert_eq!(session.messages[0].content_preview(), "hello from parent");
    assert_eq!(session.compaction, parent.compaction);
    assert_eq!(session.model, parent.model);
    assert_eq!(session.provider_key, parent.provider_key);
    assert_eq!(session.subagent_model, parent.subagent_model);
    assert_eq!(session.replay_events, parent.replay_events);
}

#[tokio::test]
async fn enter_falls_back_to_fresh_session_when_parent_missing() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let tool = SelfDevTool::new();
    let ctx = create_test_context("missing-parent", Some(repo.path().to_path_buf()));
    let output = tool
        .execute(json!({"action": "enter"}), ctx)
        .await
        .expect("selfdev enter should succeed without a persisted parent session");

    let metadata = output.metadata.expect("metadata");
    let session_id = metadata["session_id"]
        .as_str()
        .expect("session id metadata");
    assert_eq!(metadata["inherited_context"].as_bool(), Some(false));

    let session = session::Session::load(session_id).expect("load spawned session");
    assert!(session.messages.is_empty());
    assert!(session.parent_id.is_none());
    assert_eq!(
        session.working_dir.as_deref(),
        Some(repo.path().to_string_lossy().as_ref())
    );
}

#[tokio::test]
async fn reload_in_non_selfdev_session_is_upgrade_in_place() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    // Test mode short-circuits the actual server reload signal.
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");

    let mut session = session::Session::create(None, Some("Normal Session".to_string()));
    session.save().expect("save session");

    let tool = SelfDevTool::new();
    let ctx = create_test_context(&session.id, session.working_dir.clone().map(Into::into));
    let output = tool
        .execute(json!({"action": "reload"}), ctx)
        .await
        .expect("reload should route to upgrade-in-place");

    // It must NOT be the old "only available inside a self-dev session" error;
    // a regular session can reload into a newer installed build.
    assert!(
        !output
            .output
            .contains("only available inside a self-dev session")
    );
    assert!(output.output.contains("Test mode"));
}

#[tokio::test]
async fn selfdev_only_actions_require_selfdev_session() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let mut session = session::Session::create(None, Some("Normal Session".to_string()));
    session.save().expect("save session");

    let tool = SelfDevTool::new();
    for action in ["logs", "screenshot", "before-after", "build-reload"] {
        let ctx = create_test_context(&session.id, session.working_dir.clone().map(Into::into));
        let output = tool
            .execute(json!({"action": action}), ctx)
            .await
            .expect("selfdev-only action should return guidance instead of failing");
        assert!(
            output
                .output
                .contains("only available inside a self-dev session"),
            "{action} should be gated"
        );
        assert!(output.output.contains("selfdev enter"));
    }
}

#[tokio::test]
async fn find_config_reports_key_paths() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let mut session = session::Session::create(None, Some("Normal Session".to_string()));
    session.save().expect("save session");

    let tool = SelfDevTool::new();
    let ctx = create_test_context(&session.id, None);
    let output = tool
        .execute(json!({"action": "find-config"}), ctx)
        .await
        .expect("find-config should succeed");

    assert!(output.output.contains("Config file:"));
    assert!(output.output.contains("config.toml"));
    assert!(output.output.contains("Build channels"));
    let metadata = output.metadata.expect("find-config metadata");
    assert!(metadata["config_path"].as_str().is_some());
}

#[tokio::test]
async fn setup_reports_dependency_checks() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    // Test mode avoids attempting a real git clone when no repo is detected.
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut session = session::Session::create(None, Some("Normal Session".to_string()));
    session.save().expect("save session");

    let tool = SelfDevTool::new();
    let ctx = create_test_context(&session.id, Some(repo.path().to_path_buf()));
    let output = tool
        .execute(json!({"action": "setup"}), ctx)
        .await
        .expect("setup should succeed");

    assert!(output.output.contains("Self-dev setup"));
    assert!(output.output.contains("**cargo**") || output.output.contains("cargo"));
    assert!(output.output.contains("repository"));
    let metadata = output.metadata.expect("setup metadata");
    assert!(metadata["checks"].as_array().is_some());
    // The fixture repo should be detected as the repository.
    assert_eq!(
        metadata["repo_dir"].as_str(),
        Some(repo.path().to_string_lossy().as_ref())
    );
}
