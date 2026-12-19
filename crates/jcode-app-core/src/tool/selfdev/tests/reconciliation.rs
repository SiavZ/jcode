// Purpose: Check that stale pending build requests are pruned, freshly queued ones survive reconciliation, and superseded task status maps onto the request.
// Invariants: Requests older than the bootstrap grace with missing or dead task status become failed and stop blocking the queue position of new builds.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/tests/reconciliation.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn status_output_prunes_stale_pending_requests() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let mut session = session::Session::create(None, Some("Stale Build".to_string()));
    session.short_name = Some("ghost".to_string());
    session.save().expect("save session");

    let stale_status_path = temp_home.path().join("missing-selfdev.status.json");
    let source = test_source_state(std::path::Path::new("/tmp/jcode"));
    let request = BuildRequest {
        request_id: "stale-request".to_string(),
        background_task_id: Some("missing-task".to_string()),
        session_id: session.id.clone(),
        session_short_name: session.short_name.clone(),
        session_title: Some("Stale Build".to_string()),
        release_notes: None,
        reason: "stale reason".to_string(),
        repo_dir: "/tmp/jcode".to_string(),
        repo_scope: source.repo_scope.clone(),
        worktree_scope: source.worktree_scope.clone(),
        command: "scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode".to_string(),
        // Outside the bootstrap grace window: a request with a missing status
        // file is only pruned once it is old enough that the queue handler
        // cannot still be mid-spawn.
        requested_at: (Utc::now() - chrono::Duration::minutes(10)).to_rfc3339(),
        started_at: Some(Utc::now().to_rfc3339()),
        completed_at: None,
        state: BuildRequestState::Building,
        version: Some("stale-build".to_string()),
        dedupe_key: Some("stale-dedupe".to_string()),
        requested_source: Some(source),
        built_source: None,
        published_version: None,
        previous_current_version: None,
        last_progress: Some("building".to_string()),
        validated: false,
        error: None,
        output_file: None,
        status_file: Some(stale_status_path.display().to_string()),
        attached_to_request_id: None,
    };
    request.save().expect("save stale request");

    let status_output = selfdev_status_output().expect("status output");
    assert!(
        !status_output.output.contains("stale reason"),
        "stale request should be pruned from queue output"
    );

    let request = BuildRequest::load("stale-request")
        .expect("load stale request")
        .expect("stale request exists");
    assert_eq!(request.state, BuildRequestState::Failed);
    assert!(
        request
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("pruning stale self-dev build request"),
        "stale request should record why it was pruned"
    );
}

#[test]
fn freshly_queued_request_survives_reconcile_before_task_metadata_exists() {
    // Regression: the queue handler saves the request *before* spawning its
    // background task, so for a moment it has no task id / status file. A
    // concurrent reconcile (status output, another agent's queue poll, or the
    // task's own first wait_for_turn iteration) used to prune it as stale,
    // killing the build instantly with "Queued build request disappeared".
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let mut session = session::Session::create(None, Some("Fresh Build".to_string()));
    session.save().expect("save session");

    let source = test_source_state(std::path::Path::new("/tmp/jcode"));
    let request = BuildRequest {
        request_id: "fresh-request".to_string(),
        // No background task metadata yet: mid-bootstrap.
        background_task_id: None,
        session_id: session.id.clone(),
        session_short_name: session.short_name.clone(),
        session_title: Some("Fresh Build".to_string()),
        release_notes: None,
        reason: "fresh reason".to_string(),
        repo_dir: "/tmp/jcode".to_string(),
        repo_scope: source.repo_scope.clone(),
        worktree_scope: source.worktree_scope.clone(),
        command: "scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode".to_string(),
        requested_at: Utc::now().to_rfc3339(),
        started_at: None,
        completed_at: None,
        state: BuildRequestState::Queued,
        version: Some("fresh-build".to_string()),
        dedupe_key: Some("fresh-dedupe".to_string()),
        requested_source: Some(source.clone()),
        built_source: None,
        published_version: None,
        previous_current_version: None,
        last_progress: Some("queued".to_string()),
        validated: false,
        error: None,
        output_file: None,
        status_file: None,
        attached_to_request_id: None,
    };
    request.save().expect("save fresh request");

    let pending =
        BuildRequest::pending_requests_for_scope(&source.worktree_scope).expect("pending requests");
    assert!(
        pending
            .iter()
            .any(|request| request.request_id == "fresh-request"),
        "freshly queued request must stay pending during the bootstrap grace window"
    );

    let reloaded = BuildRequest::load("fresh-request")
        .expect("load fresh request")
        .expect("fresh request exists");
    assert_eq!(reloaded.state, BuildRequestState::Queued);
    assert!(reloaded.error.is_none());
}

#[tokio::test]
async fn build_ignores_stale_pending_requests_when_computing_queue_position() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());
    let _test_guard = EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let repo = create_repo_fixture();

    let mut stale_session = session::Session::create(None, Some("Stale Build".to_string()));
    stale_session.short_name = Some("ghost".to_string());
    stale_session.save().expect("save stale session");

    let stale_status_path = temp_home.path().join("stale-running.status.json");
    storage::write_json(
        &stale_status_path,
        &background::TaskStatusFile {
            task_id: "stale-task".to_string(),
            tool_name: "selfdev-build".to_string(),
            display_name: Some("selfdev build".to_string()),
            session_id: stale_session.id.clone(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: Utc::now().to_rfc3339(),
            completed_at: None,
            duration_secs: None,
            pid: None,
            owner_pid: None,
            owner_instance: None,
            detached: false,
            notify: true,
            wake: true,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        },
    )
    .expect("write stale status file");

    let source = test_source_state(repo.path());
    let stale_request = BuildRequest {
        request_id: "stale-queued-request".to_string(),
        background_task_id: Some("stale-task".to_string()),
        session_id: stale_session.id.clone(),
        session_short_name: stale_session.short_name.clone(),
        session_title: Some("Stale Build".to_string()),
        release_notes: None,
        reason: "stale blocker".to_string(),
        repo_dir: repo.path().display().to_string(),
        repo_scope: source.repo_scope.clone(),
        worktree_scope: source.worktree_scope.clone(),
        command: "scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode".to_string(),
        // Backdated beyond the 30s bootstrap grace so reconciliation treats the
        // dead-task request as genuinely stale (a fresh timestamp would keep it
        // alive and Queued, which is the bootstrap-race protection, not the
        // staleness path under test).
        requested_at: (Utc::now() - chrono::Duration::seconds(120)).to_rfc3339(),
        started_at: Some(Utc::now().to_rfc3339()),
        completed_at: None,
        state: BuildRequestState::Queued,
        version: Some("test-build".to_string()),
        dedupe_key: Some("stale-dedupe".to_string()),
        requested_source: Some(source),
        built_source: None,
        published_version: None,
        previous_current_version: None,
        last_progress: Some("queued".to_string()),
        validated: false,
        error: None,
        output_file: None,
        status_file: Some(stale_status_path.display().to_string()),
        attached_to_request_id: None,
    };
    stale_request.save().expect("save stale queued request");

    let mut live_session = session::Session::create(None, Some("Live Build".to_string()));
    live_session.short_name = Some("alpha".to_string());
    live_session.save().expect("save live session");

    let tool = SelfDevTool::new();
    let output = tool
        .execute(
            json!({"action": "build", "reason": "fresh build", "release_notes": "No user-visible changes."}),
            create_test_context(&live_session.id, Some(repo.path().to_path_buf())),
        )
        .await
        .expect("build should queue");

    let metadata = output.metadata.expect("build metadata");
    assert_eq!(metadata["queue_position"].as_u64(), Some(1));
    assert!(
        !output.output.contains("Currently blocked by"),
        "stale queued requests should not block new builds"
    );

    let stale_request = BuildRequest::load("stale-queued-request")
        .expect("load stale queued request")
        .expect("stale queued request exists");
    assert_eq!(stale_request.state, BuildRequestState::Failed);

    let task_id = metadata["task_id"].as_str().expect("task id");
    let status = wait_for_task_completion(task_id).await;
    assert_eq!(status.status, BackgroundTaskStatus::Completed);
}

#[test]
fn reconcile_pending_state_maps_superseded_background_status() {
    let _storage_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let _home_guard = EnvVarGuard::set("JCODE_HOME", temp_home.path());

    let mut session = session::Session::create(None, Some("Superseded Build".to_string()));
    session.short_name = Some("alpha".to_string());
    session.save().expect("save session");

    let status_path = temp_home.path().join("superseded.status.json");
    storage::write_json(
        &status_path,
        &background::TaskStatusFile {
            task_id: "superseded-task".to_string(),
            tool_name: "selfdev-build".to_string(),
            display_name: Some("selfdev build".to_string()),
            session_id: session.id.clone(),
            status: BackgroundTaskStatus::Superseded,
            exit_code: Some(0),
            error: Some("Build completed, but source changed before activation".to_string()),
            started_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
            duration_secs: Some(1.0),
            pid: None,
            owner_pid: None,
            owner_instance: None,
            detached: false,
            notify: true,
            wake: true,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        },
    )
    .expect("write superseded status file");

    let source = test_source_state(std::path::Path::new("/tmp/jcode"));
    let request = BuildRequest {
        request_id: "superseded-request".to_string(),
        background_task_id: Some("superseded-task".to_string()),
        session_id: session.id.clone(),
        session_short_name: session.short_name.clone(),
        session_title: Some("Superseded Build".to_string()),
        release_notes: None,
        reason: "superseded reason".to_string(),
        repo_dir: "/tmp/jcode".to_string(),
        repo_scope: source.repo_scope.clone(),
        worktree_scope: source.worktree_scope.clone(),
        command: "scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode".to_string(),
        requested_at: Utc::now().to_rfc3339(),
        started_at: Some(Utc::now().to_rfc3339()),
        completed_at: None,
        state: BuildRequestState::Building,
        version: Some("superseded-build".to_string()),
        dedupe_key: Some("superseded-dedupe".to_string()),
        requested_source: Some(source),
        built_source: None,
        published_version: None,
        previous_current_version: None,
        last_progress: Some("building".to_string()),
        validated: false,
        error: None,
        output_file: None,
        status_file: Some(status_path.display().to_string()),
        attached_to_request_id: None,
    };
    request.save().expect("save superseded request");

    let mut request = BuildRequest::load("superseded-request")
        .expect("load superseded request")
        .expect("request exists");
    assert!(
        !request
            .reconcile_pending_state()
            .expect("reconcile superseded request")
    );
    assert_eq!(request.state, BuildRequestState::Superseded);
    assert!(
        request
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("source changed before activation")
    );
}
