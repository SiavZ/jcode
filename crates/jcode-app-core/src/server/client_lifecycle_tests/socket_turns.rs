// Purpose: Drive identity-aware and legacy subscribers through catalog failures, cancellation and immediate next turns.
// Invariants: Keep the original socket usable, scope every negotiated event and deliver one peer prompt for the accepted turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/socket_turns.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/socket_turns.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn exercise_turns(
    server_task: tokio::task::JoinHandle<Result<()>>,
    mut client_reader: BufReader<crate::transport::ReadHalf>,
    mut client_writer: crate::transport::WriteHalf,
    sessions: &SessionAgents,
    connect: impl Fn() -> (
        tokio::task::JoinHandle<Result<()>>,
        crate::transport::Stream,
    ),
    terminal_provider: &TerminalSocketProvider,
    identity_capability: bool,
    cancel_first: bool,
    idle_soft_interrupt: bool,
) {
    if identity_capability {
        let session_id = sessions.read().await.keys().next().unwrap().clone();
        let (legacy_task, legacy_stream) = connect();
        let (legacy_reader, mut legacy_writer) = legacy_stream.into_split();
        let mut legacy_reader = BufReader::new(legacy_reader);
        send(
            &mut legacy_writer,
            json!({"type":"subscribe","id":1,"target_session_id":session_id}),
        )
        .await;
        until(&mut legacy_reader, |event| {
            assert!(
                !matches!(
                    event,
                    ServerEvent::TurnState { .. }
                        | ServerEvent::TurnStarted { .. }
                        | ServerEvent::TurnEvent { .. }
                ),
                "legacy attach cannot receive identity protocol"
            );
            matches!(event, ServerEvent::Done { id: 1 })
        })
        .await;
        let voice = idle_soft_interrupt && cancel_first;
        let mut prompt = json!({"type":if idle_soft_interrupt { "soft_interrupt" } else { "message" },"id":2,"content":"one shared turn", "jarvis_voice":voice});
        if idle_soft_interrupt && !voice {
            prompt["client_id"] = json!("desktop-steer");
        }
        send(&mut client_writer, prompt).await;
        tokio::time::timeout(
            Duration::from_secs(5),
            terminal_provider.first_started.notified(),
        )
        .await
        .unwrap();
        if idle_soft_interrupt {
            let pickup = |event: &ServerEvent| {
                matches!(event, ServerEvent::SoftInterruptInjected { content, point, client_ids, display_role, .. }
                    if display_role.as_deref() == voice.then_some("jarvis_user") && content == "one shared turn" && point == "turn_start"
                    && if voice { client_ids.is_empty() } else { client_ids == &["desktop-steer"] })
            };
            until(&mut client_reader, pickup).await;
            // Ruling 4: a non-voice peer gets the fork's PeerUserMessage,
            // which the check below asserts.
            if voice {
                until(&mut legacy_reader, pickup).await;
            }
        }
        if cancel_first {
            send(&mut client_writer, json!({"type":"cancel","id":3})).await;
        } else {
            terminal_provider.finish_first.notify_one();
        }
        let mut interrupted = false;
        let mut active = None;
        let mut scoped_text = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let mut line = String::new();
                assert!(client_reader.read_line(&mut line).await.unwrap() > 0);
                let event: ServerEvent = serde_json::from_str(&line).unwrap();
                assert!(!matches!(&event, ServerEvent::SoftInterruptInjected { point, .. } if point == "turn_start"));
                match event {
                    ServerEvent::TurnStarted { identity } => {
                        assert!(active.replace(identity).is_none());
                    }
                    ServerEvent::TurnEvent {
                        identity, event, ..
                    } => {
                        if idle_soft_interrupt && active.is_none() {
                            // The pickup wait may already have consumed the
                            // asynchronous TurnStarted notification.
                            active = Some(identity.clone());
                        }
                        assert_eq!(
                            active.as_ref(),
                            Some(&identity),
                            "every emission belongs to accepted runtime turn"
                        );
                        match *event {
                            ServerEvent::TextDelta { ref text } if text == "completed" => {
                                scoped_text = true
                            }
                            ServerEvent::Interrupted => {
                                interrupted = true;
                            }
                            ServerEvent::Done { id: 2 } => {
                                if !cancel_first || interrupted {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    ServerEvent::TextDelta { .. }
                    | ServerEvent::Done { id: 2 }
                    | ServerEvent::Error { id: 2, .. } => {
                        panic!("identity client received unscoped turn output")
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        if cancel_first {
            assert!(
                interrupted,
                "cancel completion must be scoped, not lost until the UI timeout"
            );
            send(
                &mut client_writer,
                json!({"type":"message","id":4,"content":"next prompt"}),
            )
            .await;
            until(&mut client_reader, |event| match event {
                ServerEvent::TurnEvent {
                    identity, event, ..
                } => {
                    assert_ne!(Some(identity), active.as_ref());
                    assert!(!matches!(event.as_ref(), ServerEvent::Error { .. }));
                    matches!(event.as_ref(), ServerEvent::Done { id: 4 })
                }
                _ => false,
            })
            .await;
            assert_eq!(terminal_provider.calls.load(Ordering::SeqCst), 2);
        } else {
            assert!(scoped_text);
        }
        let legacy_text = std::cell::Cell::new(false);
        // The other attachment learns which turn this client started, on the
        // message path and on the idle soft-interrupt path alike.
        let peer_turn = std::cell::RefCell::new(None);
        let note_peer = |event: &ServerEvent| {
            if let ServerEvent::PeerUserMessage {
                turn,
                session_id: owner,
                ..
            } = event
            {
                assert_eq!(owner.as_deref(), Some(session_id.as_str()));
                *peer_turn.borrow_mut() = Some(turn.clone());
            }
        };
        if cancel_first {
            until(&mut legacy_reader, |event| {
                note_peer(event);
                matches!(event, ServerEvent::PeerUserMessage { .. })
            })
            .await;
        }
        if !cancel_first {
            until(&mut legacy_reader, |event| {
                note_peer(event);
                assert!(!matches!(event, ServerEvent::SoftInterruptInjected { point, .. } if point == "turn_start"));
                assert!(
                    !matches!(
                        event,
                        ServerEvent::TurnState { .. }
                            | ServerEvent::TurnStarted { .. }
                            | ServerEvent::TurnEvent { .. }
                    ),
                    "legacy observer receives flat events only"
                );
                if matches!(event, ServerEvent::TextDelta { text } if text == "completed") {
                    legacy_text.set(true);
                }
                matches!(event, ServerEvent::Done { id: 2 })
            })
            .await;
            assert!(legacy_text.get());
            assert_eq!(terminal_provider.calls.load(Ordering::SeqCst), 1);
        }
        assert_eq!(
            peer_turn.into_inner(),
            Some(active.clone()),
            "the peer's PeerUserMessage must carry the started turn's identity"
        );
        sessions.clear_for_test().await;
        drop(client_writer);
        drop(client_reader);
        drop(legacy_writer);
        drop(legacy_reader);
        for task in [server_task, legacy_task] {
            tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        }
        return;
    }
    send(
        &mut client_writer,
        json!({"type":"message","id":2,"content":"first turn"}),
    )
    .await;
    tokio::time::timeout(
        Duration::from_secs(5),
        terminal_provider.first_started.notified(),
    )
    .await
    .unwrap();
    // Park the actor inside GetState, independently of the processing task
    // and event fanout. Its Ack proves it has already selected this request.
    let sessions_guard = sessions.write_for_test().await;
    send(&mut client_writer, json!({"type":"state","id":3})).await;
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Ack { id: 3 })
    })
    .await;
    terminal_provider.finish_first.notify_one();
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 2 })
    })
    .await;
    // Queue input while the actor cannot consume completion. On release,
    // both channels are ready and biased select must choose Message first.
    send(
        &mut client_writer,
        json!({"type":"message","id":4,"content":"acceptance back on laptop"}),
    )
    .await;
    drop(sessions_guard);
    let terminal = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Done { id: 4 } | ServerEvent::Error { id: 4, .. }
        )
    })
    .await;
    assert!(
        matches!(terminal, ServerEvent::Done { id: 4 }),
        "next prompt must reach model: {terminal:?}"
    );
    assert_eq!(terminal_provider.calls.load(Ordering::SeqCst), 2);
    sessions.clear_for_test().await;
    drop(client_writer);
    drop(client_reader);
    tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

pub(super) async fn exercise_catalog_failure(
    client_reader: &mut BufReader<crate::transport::ReadHalf>,
    client_writer: &mut crate::transport::WriteHalf,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    terminal_provider: &TerminalSocketProvider,
) {
    let session_id = sessions.read().await.keys().next().unwrap().clone();
    terminal_provider
        .catalog_revision
        .fetch_add(1, Ordering::SeqCst);
    terminal_provider.fail_catalog.store(true, Ordering::SeqCst);
    send(client_writer, json!({"type":"get_model_catalog","id":100})).await;
    let error = until(client_reader, |event| {
        matches!(event, ServerEvent::Error { id: 100, .. })
    })
    .await;
    assert!(matches!(error, ServerEvent::Error { message, .. }
            if message.contains("Could not refresh model catalog")));
    terminal_provider
        .fail_catalog
        .store(false, Ordering::SeqCst);
    terminal_provider
        .churn_catalog
        .store(true, Ordering::SeqCst);
    send(client_writer, json!({"type":"get_model_catalog","id":102})).await;
    let error = until(client_reader, |event| {
        matches!(event, ServerEvent::Error { id: 102, .. })
    })
    .await;
    assert!(matches!(error, ServerEvent::Error { message, .. }
            if message.contains("changed repeatedly")));
    terminal_provider
        .churn_catalog
        .store(false, Ordering::SeqCst);
    assert!(sessions.read().await.contains_key(&session_id));
    assert!(
        client_connections
            .read()
            .await
            .values()
            .any(|connection| connection.session_id == session_id)
    );
    // Reuse this exact socket, not a reconnect that could restore a closed
    // session and replay an interrupted cloud continuation. The workflow
    // below must still stream two fresh model turns from this owner.
    send(client_writer, json!({"type":"get_model_catalog","id":101})).await;
    until(client_reader, |event| {
        matches!(event, ServerEvent::History { id: 101, .. })
    })
    .await;
}
