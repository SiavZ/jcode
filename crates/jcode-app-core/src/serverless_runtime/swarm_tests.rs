// Purpose: Test tenant boundaries, upgrade waits and child sessions of hosted swarms, and hold the mock provider.
// Invariants: A tenant never reaches the swarm of another tenant.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests/hosted_workers.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::EventStream;
use serde_json::json;

#[path = "swarm_tests/hosted_workers.rs"]
mod hosted_workers;

struct Mock;
#[async_trait::async_trait]
impl Provider for Mock {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let text = serde_json::to_string(messages)?;
        ensure!(text.contains("worker-test-task"), "missing lane task");
        if text.contains("block-worker") {
            use futures::StreamExt;
            let stream = futures::stream::iter([
                Ok(StreamEvent::TokenUsage {
                    input_tokens: Some(1200),
                    output_tokens: None,
                    cache_read_input_tokens: None,
                    cache_creation_input_tokens: None,
                }),
                Ok(StreamEvent::ThinkingDelta("private worker text".into())),
                Ok(StreamEvent::TokenUsage {
                    input_tokens: None,
                    output_tokens: Some(42),
                    cache_read_input_tokens: None,
                    cache_creation_input_tokens: None,
                }),
            ]);
            return Ok(Box::pin(stream.chain(futures::stream::pending())));
        }
        Ok(Box::pin(futures::stream::iter(vec![
            Ok(StreamEvent::TextDelta("worker-test-finished".into())),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ])))
    }
    fn name(&self) -> &str {
        "mock-swarm"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Mock)
    }
}
fn tenant(dir: &std::path::Path, id: &str) -> TenantContext {
    TenantContext::hosted(
        TenantId::remote(id).unwrap(),
        dir,
        "unused",
        &jcode_serverless::auth_proxy::TenantGrantSigner::new(jcode_serverless::SecretString::new(
            "test",
        )),
        "test",
        60,
    )
    .unwrap()
}
fn call(id: &str) -> ToolContext {
    ToolContext {
        session_id: id.into(),
        message_id: "msg".into(),
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::AgentTurn,
    }
}
#[tokio::test]
async fn swarm_tenant_and_session_boundaries_and_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = tenant(dir.path(), "alpha");
    let b = tenant(dir.path(), "beta");
    let hub = Hub::default();
    let r = hub.room(&a, "same")?;
    let foreign = hub.room(&b, "same")?;
    let sibling = hub.room(&a, "other")?;
    assert!(Arc::ptr_eq(&r.limit, &sibling.limit));
    assert!(!Arc::ptr_eq(&r.limit, &foreign.limit));
    assert!(hub.room(&a, "../other").is_err());
    let worker = "gateway-swarm:::test";
    let token = CancellationToken::new();
    {
        let mut state = r.state.lock().unwrap();
        state.saved.members.insert(
            worker.into(),
            AgentInfo {
                session_id: worker.into(),
                status: Some("running".into()),
                ..Default::default()
            },
        );
        state.active.insert(worker.into(), token.clone());
        r.save(&state)?;
    }
    {
        let root = Endpoint::coordinator(
            r.clone(),
            a.clone(),
            Arc::new(Mock),
            SoftInterruptQueue::default(),
        )?;
        assert_eq!(root.active_workers_for_root(), Some(1));
        let child = Endpoint {
            caller: worker.into(),
            room: r.clone(),
            launch: None,
        };
        assert_eq!(child.active_workers_for_root(), None);
    }
    for (ctx, other) in [(&b, foreign), (&a, sibling)] {
        let session_id = other.root.clone();
        let endpoint = Endpoint::coordinator(
            other,
            ctx.clone(),
            Arc::new(Mock),
            SoftInterruptQueue::default(),
        )?;
        assert_eq!(endpoint.active_workers_for_root(), Some(0));
        for request in [
            Request::CommList {
                id: 1,
                session_id: r.root.clone(),
            },
            Request::CommStatus {
                id: 2,
                session_id: session_id.clone(),
                target_session: worker.into(),
            },
            Request::CommStop {
                id: 3,
                session_id: session_id.clone(),
                target_session: worker.into(),
                force: Some(true),
            },
            Request::CommMessage {
                id: 4,
                from_session: session_id.clone(),
                to_session: Some(r.root.clone()),
                message: "private".into(),
                to_swarm: None,
                delivery: None,
                channel: None,
                tldr: None,
                wake: None,
                require_target: true,
            },
        ] {
            assert!(endpoint.dispatch(request).await.is_err());
        }
    }
    assert!(!token.is_cancelled());
    assert!(Hub::default().room(&a, "same").is_err());
    drop(r);
    let recovered = Hub::default().room(&a, "same")?;
    let state = recovered.state.lock().unwrap();
    assert_eq!(
        state.saved.members[worker].status.as_deref(),
        Some("failed")
    );
    assert_eq!(state.saved.notices.len(), 1);
    assert!(
        Hub::default()
            .room(&b, "same")?
            .state
            .lock()
            .unwrap()
            .saved
            .members
            .is_empty()
    );
    Ok(())
}
#[tokio::test]
async fn swarm_upgrade_waits_for_final_report_without_replaying_worker() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = tenant(dir.path(), "alpha");
    let old = Hub::default().room(&ctx, "upgrade")?;
    let worker = "gateway-swarm:::draining";
    {
        let mut state = old.state.lock().unwrap();
        state.active.insert(worker.into(), CancellationToken::new());
        state.saved.members.insert(
            worker.into(),
            AgentInfo {
                session_id: worker.into(),
                status: Some("running".into()),
                ..Default::default()
            },
        );
        old.save(&state)?;
    }
    let next = Hub::default();
    let mut pending = Box::pin(next.acquire_room(&ctx, "upgrade"));
    assert!(futures::poll!(&mut pending).is_pending());
    assert!(next.acquire_room(&ctx, "../invalid").await.is_err());
    let _other = next.acquire_room(&ctx, "unrelated").await?;
    old.finish(worker, "completed", "final report".into())?;
    drop(old);
    let resumed = tokio::time::timeout(Duration::from_secs(120), pending).await??;
    let queue = SoftInterruptQueue::default();
    resumed.attach(&resumed.root, queue.clone())?;
    resumed.attach(&resumed.root, queue.clone())?;
    assert_eq!(
        resumed.state.lock().unwrap().saved.members[worker]
            .status
            .as_deref(),
        Some("completed")
    );
    let notices = queue.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].content.contains("final report"));
    Ok(())
}

#[tokio::test]
async fn swarm_real_registry_runs_and_stops_child() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let dir = tempfile::tempdir()?;
    let ctx = TenantContext::local(dir.path().to_owned());
    let hub = Hub::default();
    let room = hub.room(&ctx, "real")?;
    let provider: Arc<dyn Provider> = Arc::new(Mock);
    let registry = serverless_registry(provider.clone()).await;
    let queue = SoftInterruptQueue::default();
    let _endpoint = hub
        .attach(&ctx, "real", &registry, &provider, queue.clone())
        .await?;
    let tools = registry.definitions(None).await;
    let swarm = tools.iter().find(|t| t.name == "swarm").unwrap();
    let waits = &swarm.input_schema["properties"];
    assert!(waits.get("working_dir").is_none());
    assert!(waits.get("model").is_none());
    assert_eq!(waits["timeout_minutes"]["maximum"], 60);
    assert!(!waits.to_string().contains("todo.waiting_on"));
    let todo = tools.iter().find(|t| t.name == "todo").unwrap();
    assert!(!todo.input_schema.to_string().contains("await_members"));
    let (client, _peer) = tokio::io::duplex(8192);
    let (reader, writer) = tokio::io::split(client);
    let _disconnected = remote_exec::attach_named_session_worker_stream(
        &room.root, None, None, reader, writer, None,
    )
    .await;
    let root = &room.root;
    let list = json!({"action":"list","intent":"list workers"});
    assert!(
        registry
            .execute("swarm", list.clone(), call("foreign"))
            .await
            .is_err()
    );
    registry.execute("swarm", list, call(root)).await?;
    // Even when another worker owns the lock, obsolete spawn arguments
    // must fail without seeding a lane or poisoning the enclosing script.
    {
        let _busy = room.spawn_lock.lock().await;
        let before = crate::todo::load_todos(root)?;
        let script = r#"
            return Promise.all([1,2,3,4,5].map(i => tools.swarm({
                action:'spawn', intent:'test override', label:'invalid '+i,
                working_dir:'/work/'+i, tasks:['do not seed '+i]
            })));
        "#;
        let out = tokio::time::timeout(
            Duration::from_secs(120),
            registry.execute(
                "codemode",
                json!({"intent":"reject obsolete spawn arguments", "code":script}),
                call(root),
            ),
        )
        .await??;
        assert!(out.output.contains(SPAWN_INHERITANCE), "{}", out.output);
        assert_eq!(crate::todo::load_todos(root)?, before);
        assert!(room.state.lock().unwrap().saved.members.is_empty());
    }
    for (label, expected) in [("Todo hello", "completed"), ("block-worker", "stopped")] {
        let input = json!({"action":"spawn", "intent":"test worker", "label":label,
            "working_dir":null, "model":null,
            "tasks":[format!("worker-test-task {label}")]});
        let out = registry.execute("swarm", input, call(root)).await?;
        let id = out.metadata.unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        if expected == "stopped" {
            tokio::time::timeout(Duration::from_secs(120), async {
                while !room.state.lock().unwrap().queues.contains_key(&id) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await?;
            registry.execute("swarm",json!({"action":"message","intent":"direct message", "to_session":id,"message":"test mail"}),call(root)).await?;
            registry
                .execute(
                    "swarm",
                    json!({"action":"await_members","intent":"await worker", "session_ids":[id]}),
                    call(root),
                )
                .await?;
            registry
                .execute(
                    "swarm",
                    json!({"action":"stop","intent":"stop worker","to_session":id}),
                    call(root),
                )
                .await?;
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            while room.state.lock().unwrap().active.contains_key(&id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        let status = registry
            .execute(
                "swarm",
                json!({"action":"status","intent":"check worker","to_session":id}),
                call(root),
            )
            .await?;
        assert!(status.output.contains(expected), "{}", status.output);
        assert_eq!(crate::todo::load_todos(&id)?.len(), 1);
    }
    assert!(
        queue
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.content.contains("satisfied"))
    );
    assert!(queue.lock().unwrap().iter().any(|m| {
        m.content
            .starts_with("Agent Todo-hello completed their work.\n\nFinal response:\n")
            && m.content.contains("worker-test-finished")
    }));
    assert!(queue.lock().unwrap().iter().any(|m| {
        m.content == "Agent block-worker stopped.\n\nFinal response:\nNo report captured."
    }));
    remote_exec::unregister_session_worker(root).await;
    drop(_endpoint);
    drop(room);
    // Keeping the old registry must not pin an idle room.
    let next = Hub::default();
    let _resumed =
        tokio::time::timeout(Duration::from_secs(120), next.acquire_room(&ctx, "real")).await??;
    drop(registry);
    Ok(())
}
