// Purpose: Test automatic worker dispatch from todos and the account a worker inherits.
// Invariants: Each ready todo is dispatched once and a pinned account is never swapped.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm_tests/hosted_workers.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn hosted_todo_auto_dispatches_once_and_unlocks_from_worker_mirror() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let dir = tempfile::tempdir()?;
    let ctx = TenantContext::local(dir.path().to_owned());
    let hub = Hub::default();
    let room = hub.room(&ctx, "automated")?;
    let provider: Arc<dyn Provider> = Arc::new(Mock);
    let registry = serverless_registry(provider.clone()).await;
    let (client, _peer) = tokio::io::duplex(8192);
    let (reader, writer) = tokio::io::split(client);
    let _disconnected = remote_exec::attach_named_session_worker_stream(
        &room.root, None, None, reader, writer, None,
    )
    .await;
    let root = &room.root;
    let endpoint = hub
        .attach(
            &ctx,
            "automated",
            &registry,
            &provider,
            SoftInterruptQueue::default(),
        )
        .await?;
    // Leave one slot: the second ready lane must wait. The later phase
    // depends only on the first lane, not the coordinator's unrelated task.
    let held = room.limit.clone().acquire_many_owned(7).await?;
    let lane = |name: &str, task: &str| {
        json!({"lane":name,"owner":"worker","items":[{
        "name":task,"status":"pending","priority":"high","confidence":"plausible"}]})
    };
    let first = "worker-test-task block-worker";
    let mut later = lane("later", "worker-test-task later");
    later["dependencies"] = json!([first]);
    let plan = json!({"intent":"test auto dispatch", "phases":[
        {"phase":1,"lanes":[lane("one",first),lane("two","worker-test-task two"),
            {"lane":"mine","items":[{"name":"self","status":"pending","priority":"high","confidence":"plausible"}]}]},
        {"phase":2,"lanes":[later]}]});
    registry
        .execute(
            "codemode",
            json!({
                "intent":"plan through codemode", "code":format!("await tools.todo({plan});")
            }),
            call(root),
        )
        .await?;
    let wait = |n: usize| {
        let room = &room;
        async move {
            tokio::time::timeout(Duration::from_secs(120), async {
                loop {
                    let ready = {
                        let state = room.state.lock().unwrap();
                        state.saved.members.len() >= n && (n == 1 || state.active.len() == 1)
                    };
                    if ready {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
        }
    };
    wait(1).await?;
    let todos = crate::todo::load_todos(root)?;
    let worker = todos[0]
        .assigned_to
        .as_ref()
        .context("worker not assigned at launch")?;
    assert_eq!(endpoint.statuses()[worker], "running");
    let sample = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            if let Some(sample) = endpoint.live_statuses().remove(worker)
                && sample.output_tokens.is_some()
            {
                break sample;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(sample.phase, "thinking");
    assert_eq!(
        (sample.input_tokens, sample.output_tokens),
        (Some(1200), Some(42))
    );
    assert!(!serde_json::to_string(&sample)?.contains("private worker text"));
    assert!(!serde_json::to_string(&room.state.lock().unwrap().saved)?.contains("output_tokens"));
    let mut event = crate::bus::ToolEvent {
        session_id: "foreign".into(),
        message_id: "m".into(),
        tool_call_id: "c".into(),
        tool_name: "bash".into(),
        status: crate::bus::ToolStatus::Running,
        intent: Some("Check packages\nother line".into()),
        title: None,
    };
    assert!(!endpoint.tool_activity(&event));
    event.session_id = worker.clone();
    assert!(endpoint.tool_activity(&event));
    assert_eq!(endpoint.statuses()[worker], "running:Check packages");
    let tool = endpoint.live_statuses().remove(worker).unwrap();
    assert_eq!(tool.phase, "running_tool");
    assert_eq!(tool.tool_name.as_deref(), Some("bash"));
    assert_eq!(tool.tool_intent.as_deref(), Some("Check packages"));
    assert_eq!(tool.output_tokens, sample.output_tokens);
    let status = registry
        .execute(
            "swarm",
            json!({"action":"status","intent":"check activity","to_session":worker}),
            call(root),
        )
        .await?;
    assert!(
        status.output.contains("Activity: busy (bash)"),
        "{}",
        status.output
    );
    let list = registry
        .execute(
            "swarm",
            json!({"action":"list","intent":"check activity"}),
            call(root),
        )
        .await?;
    assert!(
        list.output.contains("Activity: working (bash)"),
        "{}",
        list.output
    );
    event.status = crate::bus::ToolStatus::Completed;
    event.tool_call_id = "previous".into();
    assert!(!endpoint.tool_activity(&event));
    event.tool_call_id = "c".into();
    assert!(endpoint.tool_activity(&event));
    assert_eq!(endpoint.statuses()[worker], "running");
    assert_eq!(endpoint.live_statuses()[worker].phase, "thinking");
    assert!(todos[1..].iter().all(|t| t.assigned_to.is_none()));
    let denied = registry
        .execute(
            "swarm",
            json!({"action":"spawn", "intent":"over limit",
        "label":"phantom", "tasks":["worker-test-task should not persist"]}),
            call(root),
        )
        .await;
    assert!(
        denied
            .unwrap_err()
            .to_string()
            .contains("tenant worker limit")
    );
    assert_eq!(crate::todo::load_todos(root)?, todos);
    drop(held);
    wait(2).await?;
    for _ in 0..3 {
        registry
            .execute("todo", json!({"intent":"rescan", "update":[]}), call(root))
            .await?;
    }
    assert_eq!(endpoint.statuses().len(), 2);
    let child = serverless_registry(provider).await;
    let _child_endpoint = Endpoint {
        caller: worker.clone(),
        room: room.clone(),
        launch: None,
    }
    .install(&child)
    .await;
    let child_tools = child.definitions(None).await;
    let child_swarm = child_tools.iter().find(|t| t.name == "swarm").unwrap();
    assert!(
        child_swarm.input_schema["properties"]
            .get("timeout_minutes")
            .is_none()
    );
    child
        .execute(
            "todo",
            json!({
                "intent":"finish lane",
                "update":[{"name":first,"status":"completed","completion_confidence":"verified"}],
                "future_work":[]
            }),
            call(worker),
        )
        .await?;
    wait(3).await?;
    let todos = crate::todo::load_todos(root)?;
    assert_eq!(todos[0].status, "completed");
    assert!(todos[2].assigned_to.is_none());
    assert!(todos[3].assigned_to.is_some());
    assert_eq!(endpoint.statuses().len(), 3);
    registry
        .execute(
            "swarm",
            json!({"action":"stop","intent":"stop worker","to_session":worker}),
            call(root),
        )
        .await?;
    tokio::time::timeout(Duration::from_secs(120), async {
        while endpoint.statuses()[worker] == "running" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    assert_eq!(endpoint.statuses()[worker], "stopped");
    assert!(!endpoint.live_statuses().contains_key(worker));
    Ok(())
}

/// Slot a has no weekly quota. Any attempt to fetch its credential, or use
/// another model, fails the loopback server's ordered request assertions.
async fn exhausted_primary_mock(
    expect_alternate: bool,
) -> (
    super::super::super::ByokTenantProvider,
    tokio::task::JoinHandle<()>,
) {
    use super::super::super::tests::{
        ALTERNATE_SECRET, credential, openai_mock, openai_routing_response, responses_sse,
    };
    let mut snapshot: serde_json::Value = serde_json::from_str(&openai_routing_response()).unwrap();
    snapshot["routing"]["routes"][0]["known_exhausted"] = true.into();
    let mut steps = vec![("get /v1/vault/routing ", 200, snapshot.to_string())];
    if expect_alternate {
        steps.extend([
            (
                "x-jcode-provider: openai#2\r\n",
                200,
                credential(ALTERNATE_SECRET),
            ),
            (
                "sk-alternate-regression-secret|model|gpt-future-native-2077|effort|high",
                200,
                responses_sse("worker on b"),
            ),
        ]);
    }
    openai_mock(steps).await
}

#[tokio::test]
async fn hosted_worker_inherits_automatic_source_or_exact_pin() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (source, automatic, succeeds) in
        [("a", true, true), ("a", false, false), ("b", false, true)]
    {
        let dir = tempfile::tempdir()?;
        let ctx = TenantContext::local(dir.path().to_owned());
        let hub = Hub::default();
        let sid = format!("route-{source}-{automatic}");
        let room = hub.room(&ctx, &sid)?;
        let (native, server) = exhausted_primary_mock(succeeds).await;
        let provider: Arc<dyn Provider> = Arc::new(native);
        provider.set_model(&format!("openai-oauth@{source}:gpt-future-native-2077"))?;
        provider.set_automatic_account_failover(automatic);
        provider.set_reasoning_effort("high")?;
        let registry = serverless_registry(provider.clone()).await;
        let _endpoint = hub
            .attach(
                &ctx,
                &sid,
                &registry,
                &provider,
                SoftInterruptQueue::default(),
            )
            .await?;
        let (client, _peer) = tokio::io::duplex(8192);
        let (reader, writer) = tokio::io::split(client);
        let _disconnected = remote_exec::attach_named_session_worker_stream(
            &room.root, None, None, reader, writer, None,
        )
        .await;
        let input = json!({"action":"spawn", "intent":"check worker routing", "label":"proof", "tasks":["worker-test-task"]});
        let result = registry.execute("swarm", input, call(&room.root)).await?;
        let id = result.metadata.unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        tokio::time::timeout(Duration::from_secs(120), async {
            while room.state.lock().unwrap().active.contains_key(&id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        server.await?;
        let state = room.state.lock().unwrap();
        let member = &state.saved.members[&id];
        let report = member
            .latest_completion_report
            .as_deref()
            .unwrap_or_default();
        if succeeds {
            assert_eq!(member.status.as_deref(), Some("completed"), "{report}");
            assert!(report.contains("worker on b"), "{report}");
            assert_eq!(provider.serving_account_key().as_deref(), Some("openai:b"));
        } else {
            assert_eq!(member.status.as_deref(), Some("failed"));
            assert!(report.contains("exhausted its usage quota"), "{report}");
            assert_eq!(provider.serving_account_key(), None);
        }
        assert_eq!(provider.oauth_account_label().as_deref(), Some(source));
    }
    Ok(())
}
