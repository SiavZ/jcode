// Purpose: Preserve the swarm implementation in bounded source parts.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Message, StreamEvent, ToolDefinition};
    use crate::provider::EventStream;
    use serde_json::json;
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
                std::future::pending::<()>().await;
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
        TenantContext::remote(
            TenantId::remote(id).unwrap(),
            dir,
            "unused",
            jcode_serverless::SecretString::new("test"),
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
        for other in [foreign, sibling] {
            let session_id = other.root.clone();
            let endpoint = Endpoint {
                caller: session_id.clone(),
                room: other,
                launch: None,
            };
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
    async fn swarm_real_registry_runs_and_stops_child() -> Result<()> {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
        let dir = tempfile::tempdir()?;
        let ctx = TenantContext::local(dir.path().to_owned());
        let hub = Hub::default();
        let room = hub.room(&ctx, "real")?;
        let provider: Arc<dyn Provider> = Arc::new(Mock);
        let registry = serverless_registry(provider.clone()).await;
        let queue = SoftInterruptQueue::default();
        hub.attach(&ctx, "real", &registry, &provider, queue.clone())
            .await?;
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
        for (label, expected) in [("Todo hello", "completed"), ("block-worker", "stopped")] {
            let input = json!({"action":"spawn", "intent":"test worker", "label":label,
                "tasks":[format!("worker-test-task {label}")]});
            let out = registry.execute("swarm", input, call(root)).await?;
            let id = out.metadata.unwrap()["session_id"]
                .as_str()
                .unwrap()
                .to_owned();
            if expected == "stopped" {
                tokio::time::timeout(Duration::from_secs(5), async {
                    while !room.state.lock().unwrap().queues.contains_key(&id) {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await?;
                registry.execute("swarm",json!({"action":"message","intent":"direct message", "to_session":id,"message":"test mail"}),call(root)).await?;
                registry.execute("swarm",json!({"action":"await_members","intent":"await worker", "session_ids":[id]}),call(root)).await?;
                registry
                    .execute(
                        "swarm",
                        json!({"action":"stop","intent":"stop worker","to_session":id}),
                        call(root),
                    )
                    .await?;
            }
            tokio::time::timeout(Duration::from_secs(15), async {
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
        Ok(())
    }
}
