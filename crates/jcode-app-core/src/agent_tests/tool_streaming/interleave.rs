// Purpose: Exercise role preservation and delivery of swarm parallelism reminders after tool results.
// Invariants: Keep interleaved roles intact and deliver the reminder to both model and client.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/tool_streaming/interleave.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test(start_paused = true)]
async fn swarm_parallelism_reminder_reaches_model_and_client_after_tool_result() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        check_swarm_parallelism_delivery(streaming).await;
    }
}

#[tokio::test]
async fn interleave_roles_survive_both_agent_loops() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let text = crate::todo::SWARM_PARALLELISM_NUDGE_MESSAGE;
    let roles = [
        ("background_task", Some(StoredDisplayRole::BackgroundTask)),
        ("user", None),
        ("jarvis_user", Some(StoredDisplayRole::JarvisUser)),
        ("system", Some(StoredDisplayRole::System)),
        ("file_activity", Some(StoredDisplayRole::FileActivity)),
    ];
    for streaming in [true, false] {
        let (mut agent, provider, _) = setup().await;
        for (role, _) in roles {
            provider
                .send(Ok(StreamEvent::SoftInterruptRelayed {
                    content: text.into(),
                    display_role: Some(role.into()),
                    client_ids: vec![],
                }))
                .await
                .unwrap();
        }
        provider
            .send(Ok(StreamEvent::TextDelta("done".into())))
            .await
            .unwrap();
        provider
            .send(Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }))
            .await
            .unwrap();
        drop(provider);
        if streaming {
            let (tx, mut rx) = tokio_mpsc::unbounded_channel();
            agent.run_turn_streaming_mpsc(tx).await.unwrap();
            let mut delivered = Vec::new();
            while let Ok(event) = rx.try_recv() {
                if let ServerEvent::SoftInterruptInjected {
                    content,
                    display_role,
                    point,
                    ..
                } = event
                    && point == "remote"
                {
                    assert_eq!(content, text);
                    delivered.push(display_role);
                }
            }
            assert_eq!(
                delivered,
                roles.map(|(name, role)| role.map(|_| name.to_owned()))
            );
        } else {
            agent.run_turn(false).await.unwrap();
        }
        let restored: Session =
            serde_json::from_slice(&serde_json::to_vec(&agent.session).unwrap()).unwrap();
        let stored = restored
            .messages
            .iter()
            .filter(|m| matches!(&m.content[..], [ContentBlock::Text { text: t, .. }] if t == text))
            .map(|m| {
                assert_eq!(m.role, Role::User);
                m.display_role
            })
            .collect::<Vec<_>>();
        assert_eq!(stored, roles.map(|(_, role)| role));
    }
}

async fn check_swarm_parallelism_delivery(streaming: bool) {
    let (mut agent, provider_tx, _) = setup().await;
    agent
        .registry
        .register(
            "swarm".into(),
            Arc::new(crate::tool::CommunicateTool::new()),
        )
        .await;
    let lease = agent.claim_server_turn().unwrap();
    lease.swarm_nudge.watch(|| Some(0));
    tokio::time::advance(Duration::from_secs(300)).await;
    for event in [start("probe"), delta("probe", "{}"), end("probe"), finish()] {
        provider_tx.send(Ok(event)).await.unwrap();
    }
    drop(provider_tx);
    let (tx, mut rx) = tokio_mpsc::unbounded_channel();
    if streaming {
        agent
            .continue_turn_after_failover(&lease, None, tx)
            .await
            .unwrap();
    } else {
        agent.run_turn_observed(&lease, false, None).await.unwrap();
    }
    let reminder = crate::todo::SWARM_PARALLELISM_NUDGE_MESSAGE;
    let mut done = false;
    let mut injections = 0;
    while let Ok(event) = rx.try_recv() {
        match event {
            ServerEvent::ToolDone { .. } => done = true,
            ServerEvent::SoftInterruptInjected {
                content,
                display_role,
                point,
                ..
            } if content == reminder => {
                assert!(done);
                assert_eq!(point, "D");
                assert_eq!(display_role.as_deref(), Some("system"));
                injections += 1;
            }
            _ => {}
        }
    }
    assert_eq!(injections, usize::from(streaming));
    let (messages, _) = agent.messages_for_provider();
    let index = messages
        .iter()
        .position(|m| message_text(m) == reminder)
        .unwrap();
    assert_eq!(messages[index].role, Role::User);
    assert!(matches!(
        messages[index - 1].content[0],
        ContentBlock::ToolResult { .. }
    ));
    assert_eq!(message_text(&messages[index + 1]), "done");
}
