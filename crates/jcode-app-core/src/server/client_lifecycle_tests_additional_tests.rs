//! Purpose: Exercise negotiated event delivery, attached request routing and cancellation.
//! Invariants: Use isolated socket fixtures for swarm requests and require acknowledgment before the terminal response.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_tests_additional_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/mcp_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: serde_json [test]
//! └── external: tokio [test]
use super::*;

#[path = "client_lifecycle_tests/mcp_controls.rs"]
mod mcp_controls;

#[cfg(unix)]
#[tokio::test]
async fn attached_swarm_requests_ack_before_reply_and_keep_the_session() {
    use super::session_metadata::{SocketClient, TestSessionEnv};
    use super::system_prompt::SystemPromptSocketFixture;
    use serde_json::json;

    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _test = TestSessionEnv::new();
    let fixture = SystemPromptSocketFixture::new();
    let mut client = SocketClient::new(&fixture);
    client.subscribe(&home, None).await;
    let binding = client.inspect().await;
    let session_id = &binding["target"]["session"];

    for request in [
        json!({"type":"comm_list_channels","id":911,"session_id":"missing-member"}),
        json!({"type":"comm_list_models","id":912,"session_id":session_id}),
    ] {
        let id = request["id"].as_u64().unwrap();
        client.send_raw(request).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut acked = false;
            loop {
                match client.next_event().await {
                    ServerEvent::Ack { id: received } if received == id => {
                        assert!(!acked, "duplicate acknowledgment for {id}");
                        acked = true;
                    }
                    ServerEvent::Error {
                        id: 911, message, ..
                    } if id == 911 => {
                        assert!(message.contains("Not in a swarm"));
                        break;
                    }
                    ServerEvent::CommListModelsResponse { id: 912, .. } if id == 912 => break,
                    ServerEvent::Error {
                        id: received,
                        message,
                        ..
                    } if received == id => {
                        panic!("{message}");
                    }
                    _ => {}
                }
            }
            assert!(acked, "reply arrived before acknowledgment for {id}");
        })
        .await
        .expect("swarm request stalled");
    }
    assert_eq!(&client.inspect().await["target"]["session"], session_id);
    client.close().await;
}

#[test]
fn identity_transport_negotiation_preserves_legacy_payload_shape() {
    let identity = crate::protocol::TurnIdentity {
        runtime_generation: "runtime".into(),
        turn_id: 7,
    };
    let wrapped = ServerEvent::TurnEvent {
        identity: identity.clone(),
        usage_recovery: None,
        event: Box::new(ServerEvent::Done { id: 99 }),
    };
    assert!(matches!(
        event_for_transport(wrapped.clone(), false),
        Some(ServerEvent::Done { id: 99 })
    ));
    assert!(matches!(
        event_for_transport(wrapped, true),
        Some(ServerEvent::TurnEvent { .. })
    ));
    let started = ServerEvent::TurnStarted { identity };
    assert!(event_for_transport(started.clone(), false).is_none());
    assert!(matches!(
        event_for_transport(started, true),
        Some(ServerEvent::TurnStarted { .. })
    ));
    assert!(
        event_for_transport(
            ServerEvent::TurnState {
                session_id: "session".into(),
                runtime_generation: "runtime".into(),
                turn_id: None,
                latest_turn_id: 7
            },
            false
        )
        .is_none()
    );
}

/// Regression for issue #428: a turn actively streaming in this session but
/// NOT owned by the cancelling connection (no local task handle: post-reload
/// reattach, server-initiated wake turns, headless recovery) must abort
/// promptly even when the control handle's stop signal is a *different
/// instance* from the streaming agent's own `graceful_shutdown` signal.
///
/// Before the fix, `cancel_processing_message` hit the NO_LOCAL_TASK branch,
/// fired the stale handle-local signal (which nothing was listening to),
/// emitted `Interrupted` immediately, and the provider stream kept generating
/// for minutes ("Interrupting..." disappears, model keeps going, eventually
/// "Interrupted [x66]").
#[test]
fn cancel_aborts_detached_streaming_turn_with_stale_stop_signal() -> anyhow::Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let session_id = "session_detached_streaming_cancel_428";

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let provider: Arc<dyn Provider> = Arc::new(NeverEndingStreamProvider);
        let registry = Registry::new(Arc::clone(&provider)).await;
        let mut session =
            crate::session::Session::create_with_id(session_id.to_string(), None, None);
        session.model = Some("never-ending-stream".to_string());
        let agent = Arc::new(Mutex::new(Agent::new_with_session(
            provider, registry, session, None,
        )));

        let (event_tx, mut event_rx) = mpsc::unbounded_channel::<ServerEvent>();

        // Start the turn the way server-initiated paths do: no entry in any
        // connection's processing-task map.
        let turn_agent = Arc::clone(&agent);
        let turn = tokio::spawn(async move {
            process_message_streaming_mpsc(turn_agent, "stream forever", Vec::new(), None, event_tx)
                .await
        });

        // Wait until the provider stream is actively producing output.
        loop {
            match tokio::time::timeout(Duration::from_secs(5), event_rx.recv()).await {
                Ok(Some(ServerEvent::TextDelta { .. })) => break,
                Ok(Some(_)) => continue,
                Ok(None) => panic!("event channel closed before streaming started"),
                Err(_) => panic!("turn never started streaming"),
            }
        }

        // Esc arrives on a connection that does not own the task. Its control
        // handle holds a stop signal instance that is NOT the streaming
        // agent's graceful_shutdown signal (stale/lost registration).
        let stale_stop_signal = InterruptSignal::new();
        let control = SessionControlHandle::cancel_only(
            session_id,
            Arc::new(std::sync::Mutex::new(Vec::new())),
            stale_stop_signal.clone(),
        );
        let (client_event_tx, _client_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
        let swarm_members = Arc::new(RwLock::new(HashMap::new()));
        let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
        let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
        let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (swarm_event_tx, _) = broadcast::channel(8);
        let mut client_is_processing = false;
        let mut message_id = None;
        let mut cancel_session_id = None;
        let mut task = None;

        cancel_processing_message(
            &mut ProcessingState {
                client_is_processing: &mut client_is_processing,
                message_id: &mut message_id,
                session_id: &mut cancel_session_id,
                task: &mut task,
            },
            &control,
            &client_event_tx,
            &SwarmStatusRefs {
                members: &swarm_members,
                swarms_by_id: &swarms_by_id,
                event_history: &event_history,
                event_counter: &event_counter,
                event_tx: &swarm_event_tx,
            },
            Some(1),
            None,
            None,
        )
        .await;

        // The streaming turn must observe the cancel and stop promptly, not
        // minutes later when the provider happens to finish (issue #428).
        let result = tokio::time::timeout(Duration::from_secs(2), turn)
            .await
            .expect("streaming turn must abort promptly after cancel (issue #428)")
            .expect("turn task join");
        result.expect("cancelled turn should checkpoint cleanly");

        // The turn is over, so its cancel registration must be gone and the
        // agent's own signal must be reset so the *next* turn is not aborted
        // by the consumed cancel.
        assert!(
            crate::turn_cancel_registry::active_turn_signals(session_id).is_empty(),
            "finished turn must unregister its cancel signal"
        );
        let agent_signal = {
            let agent_guard = agent.lock().await;
            agent_guard.graceful_shutdown_signal()
        };
        assert!(
            !agent_signal.is_set(),
            "consumed cancel must not leak into the next turn"
        );
    });
    Ok(())
}
