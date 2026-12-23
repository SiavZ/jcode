// Purpose: Exercise fallback worker creation and explicit fresh-worker preference when assigning a task.
// Invariants: Isolate configuration from developer model pins and confirm the selected worker joins the swarm.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate_tests/assignment.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/dispatch.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn communicate_assign_task_can_spawn_fallback_agent() {
    let _env_lock = crate::storage::lock_test_env();
    let runtime_dir = tempfile::TempDir::new().expect("runtime tempdir");
    let repo_dir = std::env::current_dir().expect("repo cwd");
    let socket_path = runtime_dir.path().join("jcode.sock");
    let _runtime = EnvGuard::set("JCODE_RUNTIME_DIR", runtime_dir.path());
    // Stand in for a developer config that pins spawns to an unrelated model.
    // The isolation guard below must hide it, or this test fails.
    let outer_home = tempfile::TempDir::new().expect("outer home tempdir");
    std::fs::write(
        outer_home.path().join("config.toml"),
        "[agents]\nswarm_model = \"openai-api:isolation-probe-model\"\n",
    )
    .expect("write conflicting outer config");
    let _outer_home = EnvGuard::set("JCODE_HOME", outer_home.path());
    // Keep the developer's real config (agents.swarm_model, providers) out of spawns.
    let _home = EnvGuard::set("JCODE_HOME", runtime_dir.path());
    // The env override would set agents.swarm_model regardless of JCODE_HOME.
    let _swarm_model = EnvGuard::remove("JCODE_SWARM_MODEL");
    let _socket = EnvGuard::set("JCODE_SOCKET", &socket_path);
    let _debug = EnvGuard::set("JCODE_DEBUG_CONTROL", "1");
    crate::config::invalidate_config_cache();
    assert_eq!(
        crate::config::config().agents.swarm_model,
        None,
        "spawn config must come from the isolated JCODE_HOME"
    );

    let provider: Arc<dyn Provider> = Arc::new(DelayedTestProvider {
        delay: Duration::from_millis(100),
    });
    let server = Arc::new(Server::new(provider));
    let mut server_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { server.run().await })
    };

    wait_for_server_socket(&socket_path, &mut server_task)
        .await
        .expect("server socket should be ready");

    let mut watcher = RawClient::connect(&socket_path)
        .await
        .expect("watcher should connect");
    watcher
        .subscribe(&repo_dir)
        .await
        .expect("watcher subscribe");

    let watcher_session = watcher.session_id().await.expect("watcher session id");
    let tool = CommunicateTool::new();
    let ctx = test_ctx(&watcher_session, &repo_dir);

    tool.execute(
        json!({
            "action": "assign_role",
            "target_session": watcher_session,
            "role": "coordinator"
        }),
        ctx.clone(),
    )
    .await
    .expect("self-promotion to coordinator should succeed");

    tool.execute(
        json!({
            "action": "propose_plan",
            "plan_items": [{
                "id": "task-a",
                "content": "Implement planner follow-up",
                "status": "queued",
                "priority": "high"
            }]
        }),
        ctx.clone(),
    )
    .await
    .expect("plan proposal should succeed");

    let assign_output = tool
        .execute(
            json!({
                "action": "assign_task",
                "spawn_if_needed": true
            }),
            ctx,
        )
        .await
        .expect("assign_task should spawn a fallback worker");

    assert!(
        assign_output.output.contains("spawned automatically"),
        "expected fallback spawn in output, got: {}",
        assign_output.output
    );
    assert!(
        assign_output.output.contains("task-a"),
        "expected selected task id in output, got: {}",
        assign_output.output
    );

    let spawned_session = assign_output
        .output
        .strip_prefix("Task 'task-a' assigned to ")
        .and_then(|rest| rest.strip_suffix(" (spawned automatically)"))
        .expect("assign output should include spawned session id")
        .trim()
        .to_string();

    assert!(
        !spawned_session.is_empty(),
        "spawned session id should not be empty"
    );

    wait_for_member_presence(&mut watcher, &watcher_session, &spawned_session)
        .await
        .expect("spawned fallback worker should appear in swarm");

    let members = watcher
        .comm_list(&watcher_session)
        .await
        .expect("comm_list should succeed");
    let spawned_member = members
        .iter()
        .find(|member| member.session_id == spawned_session)
        .expect("spawned worker should be listed");
    assert_eq!(spawned_member.role.as_deref(), Some("agent"));

    server_task.abort();
}

#[tokio::test]
async fn communicate_assign_task_can_prefer_fresh_spawn_over_reuse() {
    let _env_lock = crate::storage::lock_test_env();
    let runtime_dir = tempfile::TempDir::new().expect("runtime tempdir");
    let repo_dir = std::env::current_dir().expect("repo cwd");
    let socket_path = runtime_dir.path().join("jcode.sock");
    let _runtime = EnvGuard::set("JCODE_RUNTIME_DIR", runtime_dir.path());
    // Keep the developer's real config (agents.swarm_model, providers) out of spawns.
    let _home = EnvGuard::set("JCODE_HOME", runtime_dir.path());
    let _socket = EnvGuard::set("JCODE_SOCKET", &socket_path);
    let _debug = EnvGuard::set("JCODE_DEBUG_CONTROL", "1");

    let provider: Arc<dyn Provider> = Arc::new(DelayedTestProvider {
        delay: Duration::from_millis(100),
    });
    let server = Arc::new(Server::new(provider));
    let mut server_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { server.run().await })
    };

    wait_for_server_socket(&socket_path, &mut server_task)
        .await
        .expect("server socket should be ready");

    let mut watcher = RawClient::connect(&socket_path)
        .await
        .expect("watcher should connect");
    watcher
        .subscribe(&repo_dir)
        .await
        .expect("watcher subscribe");

    let watcher_session = watcher.session_id().await.expect("watcher session id");
    let tool = CommunicateTool::new();
    let ctx = test_ctx(&watcher_session, &repo_dir);

    tool.execute(
        json!({
            "action": "assign_role",
            "target_session": watcher_session,
            "role": "coordinator"
        }),
        ctx.clone(),
    )
    .await
    .expect("self-promotion to coordinator should succeed");

    let existing_output = tool
        .execute(
            json!({
                "action": "spawn",
                "label": "reusable worker"
            }),
            ctx.clone(),
        )
        .await
        .expect("existing reusable worker should spawn");
    let existing_worker = existing_output
        .output
        .strip_prefix("Spawned new agent: ")
        .and_then(|text| text.lines().next())
        .expect("spawn output should include session id")
        .trim()
        .to_string();
    wait_for_member_presence(&mut watcher, &watcher_session, &existing_worker)
        .await
        .expect("existing worker should appear in swarm");

    tool.execute(
        json!({
            "action": "propose_plan",
            "plan_items": [{
                "id": "task-b",
                "content": "Investigate a separate subsystem",
                "status": "queued",
                "priority": "high"
            }]
        }),
        ctx.clone(),
    )
    .await
    .expect("plan proposal should succeed");

    let assign_output = tool
        .execute(
            json!({
                "action": "assign_task",
                "prefer_spawn": true
            }),
            ctx,
        )
        .await
        .expect("assign_task with prefer_spawn should succeed");

    assert!(
        assign_output
            .output
            .contains("spawned by planner preference"),
        "expected planner-preference spawn in output, got: {}",
        assign_output.output
    );
    assert!(
        assign_output.output.contains("task-b"),
        "expected selected task id in output, got: {}",
        assign_output.output
    );

    let preferred_session = assign_output
        .output
        .strip_prefix("Task 'task-b' assigned to ")
        .and_then(|rest| rest.strip_suffix(" (spawned by planner preference)"))
        .expect("assign output should include preferred spawned session id")
        .trim()
        .to_string();

    assert_ne!(
        preferred_session, existing_worker,
        "prefer_spawn should choose a fresh worker instead of reusing the existing one"
    );

    wait_for_member_presence(&mut watcher, &watcher_session, &preferred_session)
        .await
        .expect("preferred spawned worker should appear in swarm");

    server_task.abort();
}
