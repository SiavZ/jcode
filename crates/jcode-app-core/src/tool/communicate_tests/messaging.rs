// Purpose: Drive a real server to check manual subagent continuation, seeded spawn lanes with summaries, and DM, message and broadcast routing scopes.
// Invariants: Targeted messages arrive with dm scope, an untargeted worker message errors instead of broadcasting, and broadcasts arrive with broadcast scope.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate_tests/messaging.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::end_to_end::{FinishingLaneProvider, assert_lane_finished};
use super::*;

#[tokio::test]
async fn manual_subagent_command_spawns_and_continue_wakes_the_same_worker() {
    let _env_lock = crate::storage::lock_test_env();
    let runtime_dir = tempfile::TempDir::new().unwrap();
    let repo_dir = std::env::current_dir().unwrap();
    let socket_path = runtime_dir.path().join("manual-subagent.sock");
    let _runtime = EnvGuard::set("JCODE_RUNTIME_DIR", runtime_dir.path());
    let _home = EnvGuard::set("JCODE_HOME", runtime_dir.path());
    let _tmp = EnvGuard::set("TMPDIR", runtime_dir.path());
    let _test = EnvGuard::set("JCODE_TEST_SESSION", "1");
    let _socket = EnvGuard::set("JCODE_SOCKET", &socket_path);
    let server = Arc::new(Server::new(Arc::new(DelayedTestProvider {
        delay: Duration::from_millis(100),
    })));
    let mut server_task = tokio::spawn(async move { server.run().await });
    wait_for_server_socket(&socket_path, &mut server_task)
        .await
        .unwrap();
    let mut client = RawClient::connect(&socket_path).await.unwrap();
    client.subscribe(&repo_dir).await.unwrap();
    let parent = client.session_id().await.unwrap();
    client
        .send_request(Request::RunSubagent {
            id: 100,
            prompt: "Review these changes".into(),
            subagent_type: "general".into(),
            model: None,
            session_id: None,
        })
        .await
        .unwrap();
    let done = client
        .read_until(
            Duration::from_secs(10),
            |event| matches!(event,ServerEvent::ToolDone {name,..} if name=="subagent"),
        )
        .await
        .unwrap();
    let ServerEvent::ToolDone { output, error, .. } = done else {
        unreachable!()
    };
    assert!(error.is_none(), "{output}");
    let worker = output
        .strip_prefix("Spawned new agent: ")
        .and_then(|text| text.lines().next())
        .unwrap()
        .to_string();
    client.wait_for_done(100).await.unwrap();
    wait_for_member_status(&mut client, &parent, &worker, "ready")
        .await
        .unwrap();
    let before = client.comm_list(&parent).await.unwrap().len();
    client
        .send_request(Request::RunSubagent {
            id: 101,
            prompt: "Also inspect the tests".into(),
            subagent_type: "general".into(),
            model: None,
            session_id: Some(worker.clone()),
        })
        .await
        .unwrap();
    let done = client
        .read_until(
            Duration::from_secs(10),
            |event| matches!(event,ServerEvent::ToolDone {name,..} if name=="subagent"),
        )
        .await
        .unwrap();
    let ServerEvent::ToolDone { output, error, .. } = done else {
        unreachable!()
    };
    assert!(error.is_none(), "{output}");
    client.wait_for_done(101).await.unwrap();
    assert_eq!(client.comm_list(&parent).await.unwrap().len(), before);
    assert!(
        client
            .comm_list(&parent)
            .await
            .unwrap()
            .iter()
            .any(|member| member.session_id == worker)
    );
    server_task.abort();
}

#[tokio::test]
async fn communicate_spawn_with_seeded_lane_and_summary_work_end_to_end() {
    let _env_lock = crate::storage::lock_test_env();
    let runtime_dir = tempfile::TempDir::new().expect("runtime tempdir");
    let repo_dir = std::env::current_dir().expect("repo cwd");
    let socket_path = runtime_dir.path().join("jcode.sock");
    let _runtime = EnvGuard::set("JCODE_RUNTIME_DIR", runtime_dir.path());
    // Keep the developer's real config (agents.swarm_model, providers) out of spawns.
    let _home = EnvGuard::set("JCODE_HOME", runtime_dir.path());
    let _socket = EnvGuard::set("JCODE_SOCKET", &socket_path);
    let _debug = EnvGuard::set("JCODE_DEBUG_CONTROL", "1");

    let provider: Arc<dyn Provider> = Arc::new(FinishingLaneProvider::new("summary worker"));
    let server = Arc::new(Server::new(provider));
    let mut server_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { server.run().await })
    };

    let socket_path = runtime_dir.path().join("jcode.sock");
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

    let spawn_output = tool
        .execute(
            json!({
                "action": "spawn",
                "label": "summary worker"
            }),
            ctx.clone(),
        )
        .await
        .expect("spawn with prompt should succeed");
    let spawned_session = spawn_output
        .output
        .strip_prefix("Spawned new agent: ")
        .and_then(|text| text.lines().next())
        .expect("spawn output should include session id")
        .trim()
        .to_string();
    assert!(
        !spawned_session.is_empty(),
        "spawned session id should not be empty"
    );

    let seeded = crate::todo::load_todos(&spawned_session)
        .expect("worker todo list must exist when spawn returns");
    assert!(!seeded.is_empty());
    assert!(
        seeded
            .iter()
            .all(|todo| todo.group.as_deref() == Some("summary worker"))
    );
    assert!(
        spawn_output
            .output
            .contains("prepopulated before startup and synced")
    );

    wait_for_member_presence(&mut watcher, &watcher_session, &spawned_session)
        .await
        .expect("spawned member should appear in swarm list");

    let summary_output = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            match tool
                .execute(
                    json!({
                        "action": "summary",
                        "target_session": spawned_session
                    }),
                    ctx.clone(),
                )
                .await
            {
                Ok(output) => break output,
                Err(err)
                    if (err.to_string().contains("Unknown session")
                        || err.to_string().contains(" is busy;"))
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(err) => panic!("summary for spawned agent should succeed: {err}"),
            }
        }
    };
    assert!(
        summary_output.output.contains("Tool call summary for"),
        "unexpected summary output: {}",
        summary_output.output
    );
    assert_lane_finished(&watcher_session, &spawned_session, "summary worker");

    server_task.abort();
}

/// `message` routes by the fields supplied (DM when `to_session` is set,
/// broadcast otherwise), while `broadcast` is a group send scoped to the
/// sender's spawned subtree (whole swarm when the sender is the coordinator).
/// Regression test for the bug where `message` and `broadcast` were identical
/// because the tool discarded `to_session`/`channel` for both.
#[tokio::test]
async fn communicate_message_routes_as_dm_while_broadcast_targets_swarm() {
    let _env_lock = crate::storage::lock_test_env();
    let runtime_dir = tempfile::TempDir::new().expect("runtime tempdir");
    let repo_dir = std::env::current_dir().expect("repo cwd");
    let socket_path = runtime_dir.path().join("jcode.sock");
    let _runtime = EnvGuard::set("JCODE_RUNTIME_DIR", runtime_dir.path());
    // Keep the developer's real config (agents.swarm_model, providers) out of spawns.
    let _home = EnvGuard::set("JCODE_HOME", runtime_dir.path());
    let _socket = EnvGuard::set("JCODE_SOCKET", &socket_path);
    let _debug = EnvGuard::set("JCODE_DEBUG_CONTROL", "1");
    // Independently created root sessions own separate swarms (83dbc36dc);
    // opt both clients into one shared swarm explicitly.
    let _swarm = EnvGuard::set("JCODE_SWARM_ID", "communicate-e2e-shared-swarm");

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

    let mut sender = RawClient::connect(&socket_path)
        .await
        .expect("sender should connect");
    let mut peer = RawClient::connect(&socket_path)
        .await
        .expect("peer should connect");
    sender.subscribe(&repo_dir).await.expect("sender subscribe");
    peer.subscribe(&repo_dir).await.expect("peer subscribe");

    let sender_session = sender.session_id().await.expect("sender session id");
    let peer_session = peer.session_id().await.expect("peer session id");

    // Ensure both sessions are part of the same swarm before messaging.
    wait_for_member_presence(&mut sender, &sender_session, &peer_session)
        .await
        .expect("peer should join the swarm");

    let tool = CommunicateTool::new();
    let ctx = test_ctx(&sender_session, &repo_dir);

    // `message` with a `to_session` should arrive at the peer scoped as a DM.
    let dm_output = tool
        .execute(
            json!({
                "action": "message",
                "message": "ping-dm",
                "to_session": peer_session.clone()
            }),
            ctx.clone(),
        )
        .await
        .expect("message with to_session should succeed");
    assert!(
        dm_output.output.contains("Direct message sent to"),
        "message with to_session should report a DM, got: {}",
        dm_output.output
    );
    let dm_scope = peer
        .next_message_notification(Duration::from_secs(5))
        .await
        .expect("peer should receive the targeted message");
    assert_eq!(
        dm_scope.as_deref(),
        Some("dm"),
        "message with to_session should be delivered with dm scope"
    );

    // A long DM without a sender summary must still deliver.
    let long_dm_output = tool
        .execute(
            json!({
                "action": "dm",
                "message": format!("long-dm {}", "x".repeat(244)),
                "to_session": peer_session.clone()
            }),
            ctx.clone(),
        )
        .await
        .expect("long DM without tldr should succeed");
    assert!(long_dm_output.output.contains("Direct message sent to"));
    assert_eq!(
        peer.next_message_notification(Duration::from_secs(5))
            .await
            .expect("peer should receive long DM")
            .as_deref(),
        Some("dm")
    );

    // Broadcasts are scoped to the sender's spawned subtree; the coordinator
    // keeps whole-swarm reach as an escape hatch. The peer was not spawned by
    // the sender, so promote the sender to coordinator (self-promotion is
    // allowed while the swarm has no coordinator) so the broadcast reaches it.
    // A non-coordinator `message` with no target is a mistake (forgot
    // to_session): it errors instead of broadcasting. The peer is a plain
    // agent here; the sender was elected coordinator on join.
    let peer_ctx = test_ctx(&peer_session, &repo_dir);
    let untargeted = tool
        .execute(
            json!({"action": "message", "message": "oops"}),
            peer_ctx.clone(),
        )
        .await;
    assert!(
        untargeted
            .as_ref()
            .err()
            .is_some_and(|e| e.to_string().contains("needs a target")),
        "worker message without a target should be rejected: {:?}",
        untargeted.map(|o| o.output)
    );
    // The same worker can still reach the coordinator directly.
    tool.execute(
        json!({"action": "message", "message": "hi boss", "to_session": sender_session.clone()}),
        peer_ctx,
    )
    .await
    .expect("worker message with a target still works");
    sender
        .next_message_notification(Duration::from_secs(5))
        .await
        .expect("coordinator should receive the worker's message");

    let assign_output = tool
        .execute(
            json!({
                "action": "assign_role",
                "target_session": sender_session.clone(),
                "role": "coordinator"
            }),
            ctx.clone(),
        )
        .await
        .expect("self-promotion to coordinator should succeed");
    assert!(
        assign_output.output.contains("Assigned role 'coordinator'"),
        "unexpected assign_role output: {}",
        assign_output.output
    );

    // The coordinator may message everyone by omitting the target.
    let to_all = tool
        .execute(
            json!({"action": "message", "message": "hello-all"}),
            ctx.clone(),
        )
        .await
        .expect("coordinator message without target should broadcast");
    assert!(
        to_all.output.contains("Broadcast sent"),
        "{}",
        to_all.output
    );
    assert_eq!(
        peer.next_message_notification(Duration::from_secs(5))
            .await
            .expect("peer should receive the coordinator's message")
            .as_deref(),
        Some("broadcast")
    );

    // `broadcast` should reach the peer scoped as a broadcast even though no
    // explicit target is supplied.
    let broadcast_output = tool
        .execute(
            json!({
                "action": "broadcast",
                "message": "ping-all"
            }),
            ctx.clone(),
        )
        .await
        .expect("broadcast should succeed");
    assert!(
        broadcast_output
            .output
            .contains("Broadcast sent to your spawned subtree"),
        "broadcast should report a subtree-scoped group send, got: {}",
        broadcast_output.output
    );
    let broadcast_scope = peer
        .next_message_notification(Duration::from_secs(5))
        .await
        .expect("peer should receive the broadcast");
    assert_eq!(
        broadcast_scope.as_deref(),
        Some("broadcast"),
        "broadcast should be delivered with broadcast scope"
    );

    server_task.abort();
}
