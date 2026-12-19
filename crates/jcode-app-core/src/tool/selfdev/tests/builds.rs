// Purpose: Check that builds queue in the background, dedupe identical requests into attached watchers, cancel cleanly and chain into reload.
// Invariants: Each test isolates JCODE_HOME in test-session mode and waits for its background tasks to finish before asserting final request states.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn build_allows_omitted_reason_and_release_notes_for_fast_hot_reload() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let tool = SelfDevTool::new();
    let ctx = create_test_context("build-session", Some(repo.path().to_path_buf()));
    let output = tool
        .execute(json!({"action": "build"}), ctx)
        .await
        .expect("build without reason or release_notes should queue immediately");

    assert!(output.output.contains("Self-dev build queued"));
    let request_id = output
        .metadata
        .as_ref()
        .and_then(|meta| meta["request_id"].as_str())
        .expect("request_id");
    let request = BuildRequest::load(request_id)
        .expect("load request")
        .expect("request exists");
    assert_eq!(request.reason, "selfdev build");
    assert_eq!(request.release_notes, None);
    let task_id = output
        .metadata
        .as_ref()
        .and_then(|meta| meta["task_id"].as_str())
        .expect("task_id");
    let _ = background::global()
        .wait(task_id, std::time::Duration::from_secs(5), false)
        .await;
}

#[tokio::test]
async fn build_queues_background_tasks_and_reports_queue_status() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut session_one = session::Session::create(None, Some("First build session".to_string()));
    session_one.short_name = Some("alpha".to_string());
    session_one.save().expect("save session one");

    let mut session_two = session::Session::create(None, Some("Second build session".to_string()));
    session_two.short_name = Some("beta".to_string());
    session_two.save().expect("save session two");

    let tool = SelfDevTool::new();
    let first = tool
        .execute(
            json!({"action": "build", "reason": "first reason", "release_notes": "First highlight"}),
            create_test_context(&session_one.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("first build should queue");
    let second = tool
        .execute(
            json!({"action": "build", "reason": "second reason", "release_notes": "From attached session"}),
            create_test_context(&session_two.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("second build should queue");

    for output in [&first.output, &second.output] {
        assert!(output.contains(crate::tool::BACKGROUND_WAIT_GUIDANCE));
        assert!(!output.contains("Use `bg"));
    }
    let first_meta = first.metadata.expect("first metadata");
    let second_meta = second.metadata.expect("second metadata");
    let first_task_id = first_meta["task_id"].as_str().expect("first task id");
    let second_task_id = second_meta["task_id"].as_str().expect("second task id");

    let parent = BuildRequest::load(first_meta["request_id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(parent.release_notes.as_deref(), Some("First highlight"));
    assert_eq!(
        parent.public_build_notes().as_deref(),
        Some("First highlight\nFrom attached session")
    );
    assert_eq!(first_meta["queue_position"].as_u64(), Some(1));
    assert_eq!(second_meta["deduped"].as_bool(), Some(true));
    assert!(
        second
            .output
            .contains("attached instead of spawning a duplicate build")
    );

    let status_output = selfdev_status_output().expect("status output");
    assert!(status_output.output.contains("## Build Queue"));
    assert!(status_output.output.contains("first reason"));
    assert!(status_output.output.contains("Attached watchers: 1"));
    assert!(
        status_output
            .output
            .contains("Target version: `test-build`")
    );

    let first_status = wait_for_task_completion(first_task_id).await;
    let second_status = wait_for_task_completion(second_task_id).await;
    assert_eq!(first_status.status, BackgroundTaskStatus::Completed);
    assert_eq!(second_status.status, BackgroundTaskStatus::Completed);

    let request_one =
        BuildRequest::load(first_meta["request_id"].as_str().expect("first request id"))
            .expect("load request one")
            .expect("request one exists");
    let request_two = BuildRequest::load(
        second_meta["request_id"]
            .as_str()
            .expect("second request id"),
    )
    .expect("load request two")
    .expect("request two exists");
    assert_eq!(request_one.state, BuildRequestState::Completed);
    assert_eq!(request_two.state, BuildRequestState::Completed);
}

#[tokio::test]
async fn build_reload_waits_for_build_then_reloads() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut session = session::Session::create(None, Some("Build+reload session".to_string()));
    session.is_canary = true;
    session.short_name = Some("gamma".to_string());
    session.save().expect("save session");

    // The reload phase blocks on a server ack. Spawn a watcher that mirrors the
    // server: it observes reload signals and acknowledges them so the inline
    // reload can complete deterministically in test mode. It keeps acking every
    // signal it sees (the RELOAD_SIGNAL channel is a process-global shared by
    // parallel tests, and `wait_for_reload_ack` matches by request id, so acking
    // unrelated/stale signals is harmless).
    let mut signal_rx = server::subscribe_reload_signal_for_tests();
    let acker = tokio::spawn(async move {
        if let Some(signal) = signal_rx.borrow_and_update().clone() {
            server::acknowledge_reload_signal(&signal);
        }
        while signal_rx.changed().await.is_ok() {
            if let Some(signal) = signal_rx.borrow_and_update().clone() {
                server::acknowledge_reload_signal(&signal);
            }
        }
    });

    let tool = SelfDevTool::new();
    let output = tool
        .execute(
            json!({"action": "build-reload", "reason": "private coordination", "context": "private context", "release_notes": " Public highlight "}),
            create_test_context(&session.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("build-reload should succeed");

    acker.abort();

    assert!(
        output.output.contains("Build completed successfully"),
        "unexpected output: {}",
        output.output
    );
    let meta = output.metadata.expect("build-reload metadata");
    assert_eq!(meta["phase"].as_str(), Some("reload"));
    assert_eq!(meta["build_finished"].as_bool(), Some(true));
    assert_eq!(meta["build_succeeded"].as_bool(), Some(true));

    let request_id = meta["request_id"].as_str().expect("request id in metadata");
    let request = BuildRequest::load(request_id)
        .expect("load request")
        .expect("request exists");
    assert_eq!(request.state, BuildRequestState::Completed);
    assert_eq!(request.release_notes.as_deref(), Some("Public highlight"));
    let mut legacy = serde_json::to_value(&request).unwrap();
    legacy.as_object_mut().unwrap().remove("release_notes");
    assert!(
        serde_json::from_value::<BuildRequest>(legacy)
            .unwrap()
            .release_notes
            .is_none()
    );
}

#[tokio::test]
async fn build_dedupes_identical_reason_and_version_with_attached_watcher() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut session_one = session::Session::create(None, Some("Build A".to_string()));
    session_one.short_name = Some("alpha".to_string());
    session_one.save().expect("save session one");

    let mut session_two = session::Session::create(None, Some("Build B".to_string()));
    session_two.short_name = Some("beta".to_string());
    session_two.save().expect("save session two");

    let tool = SelfDevTool::new();
    let first = tool
        .execute(
            json!({"action": "build", "reason": "same reason", "release_notes": "No user-visible changes."}),
            create_test_context(&session_one.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("first build should queue");
    let second = tool
        .execute(
            json!({"action": "build", "reason": "same reason", "release_notes": "No user-visible changes."}),
            create_test_context(&session_two.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("second build should attach");

    let first_meta = first.metadata.expect("first metadata");
    let second_meta = second.metadata.expect("second metadata");
    assert_eq!(second_meta["deduped"].as_bool(), Some(true));
    assert_eq!(
        second_meta["duplicate_of"]["request_id"].as_str(),
        first_meta["request_id"].as_str()
    );

    let status_output = selfdev_status_output().expect("status output");
    assert!(status_output.output.contains("Attached watchers: 1"));
    assert!(status_output.output.contains("alpha"));
    assert!(status_output.output.contains("beta"));

    let first_status = wait_for_task_completion(first_meta["task_id"].as_str().unwrap()).await;
    let second_status = wait_for_task_completion(second_meta["task_id"].as_str().unwrap()).await;
    assert_eq!(first_status.status, BackgroundTaskStatus::Completed);
    assert_eq!(second_status.status, BackgroundTaskStatus::Completed);

    let watcher_request = BuildRequest::load(second_meta["request_id"].as_str().unwrap())
        .expect("load watcher request")
        .expect("watcher request exists");
    assert_eq!(watcher_request.state, BuildRequestState::Completed);
    assert_eq!(
        watcher_request.attached_to_request_id.as_deref(),
        first_meta["request_id"].as_str()
    );
}

#[tokio::test]
async fn cancel_build_marks_request_cancelled_and_removes_it_from_queue() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut session_one = session::Session::create(None, Some("Build A".to_string()));
    session_one.short_name = Some("alpha".to_string());
    session_one.save().expect("save session one");

    let mut session_two = session::Session::create(None, Some("Build B".to_string()));
    session_two.short_name = Some("beta".to_string());
    session_two.save().expect("save session two");

    let tool = SelfDevTool::new();
    let first = tool
        .execute(
            json!({"action": "build", "reason": "keep building", "release_notes": "No user-visible changes."}),
            create_test_context(&session_one.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("first build should queue");
    let second = tool
        .execute(
            json!({"action": "build", "reason": "cancel me", "release_notes": "No user-visible changes."}),
            create_test_context(&session_two.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("second build should queue");

    let second_meta = second.metadata.expect("second metadata");
    let cancel = tool
        .execute(
            json!({
                "action": "cancel-build",
                "request_id": second_meta["request_id"].as_str().unwrap()
            }),
            create_test_context(&session_two.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("cancel should succeed");

    assert!(cancel.output.contains("Cancelled self-dev build request"));

    let second_status = wait_for_task_completion(second_meta["task_id"].as_str().unwrap()).await;
    assert_eq!(second_status.status, BackgroundTaskStatus::Failed);

    let cancelled_request = BuildRequest::load(second_meta["request_id"].as_str().unwrap())
        .expect("load cancelled request")
        .expect("cancelled request exists");
    assert_eq!(cancelled_request.state, BuildRequestState::Cancelled);

    let status_output = selfdev_status_output().expect("status output");
    assert!(status_output.output.contains("keep building"));
    assert!(!status_output.output.contains("cancel me"));

    let first_meta = first.metadata.expect("first metadata");
    let first_status = wait_for_task_completion(first_meta["task_id"].as_str().unwrap()).await;
    assert_eq!(first_status.status, BackgroundTaskStatus::Completed);
}
