use super::*;

#[derive(Clone, Default)]
pub(super) struct SdkCallbackProvider {
    calls: Arc<std::sync::atomic::AtomicUsize>,
}
#[async_trait]
impl Provider for SdkCallbackProvider {
    async fn complete(
        &self,
        _: &[Message],
        tools: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "read");
        assert_eq!(tools[0].description, "SDK read callback");
        let events = if self.calls.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
            vec![
                StreamEvent::ToolUseStart {
                    id: "model-call".into(),
                    name: "read".into(),
                },
                StreamEvent::ToolInputDelta("{}".into()),
                StreamEvent::ToolUseEnd,
                StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                },
            ]
        } else {
            vec![
                StreamEvent::TextDelta("callback completed".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }
    fn name(&self) -> &str {
        "sdk-callback-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[derive(Clone, Default)]
struct TerminalSocketProvider {
    calls: Arc<std::sync::atomic::AtomicUsize>,
    first_started: Arc<tokio::sync::Notify>,
    finish_first: Arc<tokio::sync::Notify>,
    fail_catalog: Arc<std::sync::atomic::AtomicBool>,
    churn_catalog: Arc<std::sync::atomic::AtomicBool>,
    catalog_revision: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Provider for TerminalSocketProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.first_started.notify_one();
            self.finish_first.notified().await;
        }
        Ok(Box::pin(stream::iter(vec![
            Ok(StreamEvent::TextDelta("completed".into())),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ])))
    }

    fn name(&self) -> &str {
        "terminal-socket-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn available_models_display(&self) -> Vec<String> {
        assert!(
            !self.fail_catalog.load(Ordering::SeqCst),
            "injected catalog worker failure"
        );
        vec![self.model()]
    }

    fn catalog_sharing_identity(&self) -> Option<String> {
        if self.churn_catalog.load(Ordering::SeqCst) {
            self.catalog_revision.fetch_add(1, Ordering::SeqCst);
        }
        Some(format!(
            "terminal-socket/{:p}/{}",
            Arc::as_ptr(&self.calls),
            self.catalog_revision.load(Ordering::SeqCst)
        ))
    }
}

#[tokio::test]
async fn terminal_done_then_immediate_message_socket_dispatches_next_turn() {
    sdk_socket_workflow(false, true, false).await;
}

#[tokio::test]
async fn sdk_socket_configure_list_callback_and_busy_rejection() {
    sdk_socket_workflow(false, false, false).await;
}

#[tokio::test]
async fn user_response_socket_registration_follows_explicit_capability() {
    sdk_socket_workflow(true, false, false).await;
}

#[tokio::test]
async fn scoped_and_legacy_socket_subscribers_receive_compatible_turn_streams() {
    sdk_socket_workflow(false, true, true).await;
}

#[tokio::test]
async fn scoped_cancel_socket_immediately_dispatches_next_prompt() {
    sdk_socket_cancel_workflow(false, true, true, true, false, false).await;
}

#[tokio::test]
async fn idle_soft_interrupt_without_client_id_is_picked_up_before_cancel() {
    sdk_socket_cancel_workflow(false, true, true, true, true, false).await;
}

#[tokio::test]
async fn idle_soft_interrupt_with_client_id_is_visible_to_peer_once() {
    sdk_socket_cancel_workflow(false, true, true, false, true, false).await;
}

#[tokio::test]
async fn catalog_failure_preserves_remote_socket_owner_and_next_turn() {
    sdk_socket_cancel_workflow(false, true, true, false, false, true).await;
}

pub(super) async fn sdk_socket_workflow(
    response_only: bool,
    terminal_race: bool,
    identity_capability: bool,
) {
    sdk_socket_cancel_workflow(
        response_only,
        terminal_race,
        identity_capability,
        false,
        false,
        false,
    )
    .await;
}

async fn sdk_socket_cancel_workflow(
    response_only: bool,
    terminal_race: bool,
    identity_capability: bool,
    cancel_first: bool,
    idle_soft_interrupt: bool,
    catalog_failure: bool,
) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let terminal_provider = TerminalSocketProvider::default();
    let provider_template: Arc<dyn Provider> = if terminal_race {
        Arc::new(terminal_provider.clone())
    } else {
        Arc::new(SdkCallbackProvider::default())
    };

    let sessions: SessionAgents =
        Arc::new(crate::server::SessionManager::from_agents(HashMap::new()));
    let global_session_id = Arc::new(RwLock::new(String::new()));
    let client_count = Arc::new(RwLock::new(0usize));
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let shared_context = Arc::new(RwLock::new(HashMap::new()));
    let swarm_plans = Arc::new(RwLock::new(HashMap::new()));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::new()));
    let file_touch = FileTouchService::new();
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions_by_session = Arc::new(RwLock::new(HashMap::new()));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let (_debug_response_tx, _) = broadcast::channel(8);
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (_global_event_tx, _) = broadcast::channel(8);
    let global_is_processing = Arc::new(RwLock::new(false));
    let shutdown_signals = Arc::new(RwLock::new(HashMap::new()));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let mcp_pool = Arc::new(crate::mcp::SharedMcpPool::from_default_config());

    let connect = || {
        let (server_stream, client_stream) = crate::transport::Stream::pair().expect("socket pair");
        let server_task = tokio::spawn(handle_client(
            server_stream,
            Arc::clone(&sessions),
            _global_event_tx.clone(),
            provider_template.clone(),
            global_is_processing.clone(),
            global_session_id.clone(),
            client_count.clone(),
            Arc::clone(&client_connections),
            swarm_members.clone(),
            swarms_by_id.clone(),
            shared_context.clone(),
            swarm_plans.clone(),
            swarm_coordinators.clone(),
            file_touch.clone(),
            channel_subscriptions.clone(),
            channel_subscriptions_by_session.clone(),
            client_debug_state.clone(),
            _debug_response_tx.clone(),
            event_history.clone(),
            event_counter.clone(),
            swarm_event_tx.clone(),
            "jcode-test".to_string(),
            "🧪".to_string(),
            mcp_pool.clone(),
            shutdown_signals.clone(),
            soft_interrupt_queues.clone(),
            AwaitMembersRuntime::default(),
            SwarmMutationRuntime::default(),
        ));
        (server_task, client_stream)
    };
    let (server_task, client_stream) = connect();

    let (client_reader, mut client_writer) = client_stream.into_split();
    let mut client_reader = BufReader::new(client_reader);

    async fn send(writer: &mut crate::transport::WriteHalf, value: serde_json::Value) {
        writer
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
    }
    async fn until(
        reader: &mut BufReader<crate::transport::ReadHalf>,
        predicate: impl Fn(&ServerEvent) -> bool,
    ) -> ServerEvent {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                let event: ServerEvent = serde_json::from_str(&line).unwrap();
                if predicate(&event) {
                    return event;
                }
            }
        })
        .await
        .expect("daemon event timeout")
    }
    use serde_json::json;
    send(
        &mut client_writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path(),"supports_turn_identity":identity_capability}),
    )
    .await;
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 1 })
    })
    .await;
    send(&mut client_writer, json!({"type":"get_history","id":99})).await;
    let saw_bootstrap = std::cell::Cell::new(false);
    until(&mut client_reader, |e| {
        if matches!(e, ServerEvent::TurnState { .. }) {
            saw_bootstrap.set(true);
        }
        matches!(e, ServerEvent::History { id: 99, .. })
    })
    .await;
    assert_eq!(
        saw_bootstrap.get(),
        identity_capability,
        "bootstrap must be negotiated"
    );
    {
        // A stored todo change reaches the attached client without a
        // `get_todos` request, and tells it that polling is unnecessary.
        let session_id = sessions.read().await.keys().next().unwrap().clone();
        let todos: Vec<crate::todo::TodoItem> = serde_json::from_value(json!([
            {"id":"pushed","content":"Pushed without a poll","priority":"high","status":"in_progress"}
        ]))
        .unwrap();
        crate::todo::save_todos(&session_id, &todos).unwrap();
        let pushed = until(&mut client_reader, |event| {
            matches!(event, ServerEvent::Todos { .. })
        })
        .await;
        assert!(
            matches!(&pushed, ServerEvent::Todos { session_id: id, payload, pushes: true }
                if *id == session_id && payload.contains("Pushed without a poll")),
            "unexpected todo push: {pushed:?}"
        );
        // Another session's write must not reach this client. Bus events are
        // delivered in order, so a leaked push would arrive before the push
        // for the write to this session that follows it.
        crate::todo::save_todos("some-other-session", &todos).unwrap();
        let second: Vec<crate::todo::TodoItem> = serde_json::from_value(json!([
            {"id":"pushed","content":"Second push","priority":"high","status":"completed"}
        ]))
        .unwrap();
        crate::todo::save_todos(&session_id, &second).unwrap();
        let next = until(&mut client_reader, |event| {
            matches!(event, ServerEvent::Todos { .. })
        })
        .await;
        assert!(
            matches!(&next, ServerEvent::Todos { session_id: id, payload, .. }
                if *id == session_id && payload.contains("Second push")),
            "expected only this session's second write, got: {next:?}"
        );
    }
    {
        // A forwarded wake that no turn here can adopt (this provider has no
        // self-started turns) ends without reaching the model.
        let wake = format!("{} (wake gone)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        send(
            &mut client_writer,
            json!({"type":"message","id":90,"content":wake}),
        )
        .await;
        until(&mut client_reader, |e| {
            matches!(e, ServerEvent::Done { id: 90 })
        })
        .await;
        assert_eq!(terminal_provider.calls.load(Ordering::SeqCst), 0);
    }
    if catalog_failure {
        let session_id = sessions.read().await.keys().next().unwrap().clone();
        terminal_provider
            .catalog_revision
            .fetch_add(1, Ordering::SeqCst);
        terminal_provider.fail_catalog.store(true, Ordering::SeqCst);
        send(
            &mut client_writer,
            json!({"type":"get_model_catalog","id":100}),
        )
        .await;
        let error = until(&mut client_reader, |event| {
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
        send(
            &mut client_writer,
            json!({"type":"get_model_catalog","id":102}),
        )
        .await;
        let error = until(&mut client_reader, |event| {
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
        send(
            &mut client_writer,
            json!({"type":"get_model_catalog","id":101}),
        )
        .await;
        until(&mut client_reader, |event| {
            matches!(event, ServerEvent::History { id: 101, .. })
        })
        .await;
    }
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
    if terminal_race {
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
        return;
    }
    if response_only {
        // Exercise actual Desktop/TUI Subscribe snapshots, including disabling
        // the tool again on a repeated subscription rather than retaining it.
        for (index, capability) in [false, true, false].into_iter().enumerate() {
            let id = 100 + index as u64 * 2;
            send(
                &mut client_writer,
                json!({
                    "type": "subscribe",
                    "id": id,
                    "working_dir": home._home.path(),
                    "supports_pdf_panels": true,
                    "supports_user_response": capability,
                }),
            )
            .await;
            until(
                &mut client_reader,
                |e| matches!(e, ServerEvent::Done { id: done } if *done == id),
            )
            .await;
            send(&mut client_writer, json!({"type":"list_tools","id":id + 1})).await;
            let ServerEvent::Tools { tools, .. } = until(
                &mut client_reader,
                |e| matches!(e, ServerEvent::Tools { id: listed, .. } if *listed == id + 1),
            )
            .await
            else {
                panic!("expected tool list")
            };
            assert_eq!(tools.iter().any(|t| t.name == "user_response"), capability);
        }
        // This test exercises catalog gating, not the 30-second retention of
        // idle unsaved sessions. Remove the isolated fixture before detaching.
        sessions.clear_for_test().await;
        drop(client_writer);
        drop(client_reader);
        tokio::time::timeout(Duration::from_secs(5), server_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        return;
    }
    // Restrictive overlays are process-global and intentionally outlive their
    // owner's disconnect; remove this fixture's overlay even if an assertion fails.
    struct OverlayCleanup(String);
    impl Drop for OverlayCleanup {
        fn drop(&mut self) {
            crate::tool::sdk::remove_session(&self.0);
        }
    }
    let _overlay_cleanup = OverlayCleanup(sessions.read().await.keys().next().unwrap().clone());
    // A catalog/startup task can hold the Agent without an active turn. Tool
    // registration must wait for that work, not return a spurious busy error.
    let startup_agent = sessions.read().await.values().next().unwrap().clone();
    let startup_guard = startup_agent.lock_owned().await;
    let release_startup = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(startup_guard);
    });
    send(&mut client_writer, json!({"type":"configure_tools","id":2,"tools":{"enabled":[],"custom":[{"name":"read","description":"SDK read callback","parameters":{"type":"object"}}]}})).await;
    let configured = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Ack { id: 2 } | ServerEvent::Error { id: 2, .. }
        )
    })
    .await;
    release_startup.await.unwrap();
    assert!(
        matches!(configured, ServerEvent::Ack { .. }),
        "{configured:?}"
    );
    send(&mut client_writer, json!({"type":"list_tools","id":3})).await;
    let ServerEvent::Tools { tools, .. } = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Tools { id: 3, .. } | ServerEvent::Error { id: 3, .. }
        )
    })
    .await
    else {
        panic!("expected tools")
    };
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "read");
    send(
        &mut client_writer,
        json!({"type":"message","id":4,"content":"call read"}),
    )
    .await;
    let ServerEvent::ToolCall { call_id, name, .. } = until(&mut client_reader, |e| {
        matches!(e, ServerEvent::ToolCall { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(name, "read");
    send(
        &mut client_writer,
        json!({"type":"configure_tools","id":5,"tools":{}}),
    )
    .await;
    let busy = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Ack { id: 5 } | ServerEvent::Error { id: 5, .. }
        )
    })
    .await;
    assert!(
        matches!(busy, ServerEvent::Error { .. }),
        "must not ack invalid/busy config: {busy:?}"
    );
    send(
        &mut client_writer,
        json!({"type":"tool_approval_response","id":51,"request_id":"other","allow":false}),
    )
    .await;
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 51 })
    })
    .await;
    {
        let connections = client_connections.read().await;
        let info = connections.values().next().unwrap();
        assert!(info.is_processing);
        assert_eq!(info.current_tool_name.as_deref(), Some("read"));
    }

    send(
        &mut client_writer,
        json!({"type":"soft_interrupt","id":52,"client_id":"queued","content":"follow up"}),
    )
    .await;
    send(
        &mut client_writer,
        json!({"type":"cancel_soft_interrupts","id":53,"client_ids":["queued"]}),
    )
    .await;
    let receipts = std::cell::Cell::new(0);
    until(&mut client_reader, |e| {
        if matches!(e, ServerEvent::Ack { id: 52 }) {
            receipts.set(receipts.get() + 1);
        }
        matches!(e, ServerEvent::SoftInterruptsCancelled { id: 53, cancelled, .. } if cancelled == &["queued"])
    }).await;
    assert_eq!(receipts.get(), 1);
    send(
        &mut client_writer,
        json!({"type":"tool_result","id":6,"call_id":call_id,"output":"SDK read output"}),
    )
    .await;
    let acknowledged = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Ack { id: 6 } | ServerEvent::Error { id: 6, .. }
        )
    })
    .await;
    assert!(
        matches!(acknowledged, ServerEvent::Ack { .. }),
        "{acknowledged:?}"
    );
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 4 })
    })
    .await;

    {
        let connections = client_connections.read().await;
        let info = connections.values().next().unwrap();
        assert!(!info.is_processing);
        assert!(info.current_tool_name.is_none());
    }

    let session_a = sessions.read().await.keys().next().unwrap().clone();
    let (observer_task, observer_stream) = connect();
    let (observer_reader, mut observer_writer) = observer_stream.into_split();
    let mut observer_reader = BufReader::new(observer_reader);
    send(&mut observer_writer, json!({"type":"subscribe","id":20,"working_dir":home._home.path(),"target_session_id":session_a})).await;
    until(&mut observer_reader, |e| {
        matches!(e, ServerEvent::Done { id: 20 })
    })
    .await;

    // Explicit detach releases SDK ownership even while the socket stays open.
    send(
        &mut client_writer,
        json!({"type":"prepare_disconnect","id":21}),
    )
    .await;
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 21 })
    })
    .await;
    let tools = json!({"enabled":[],"custom":[{"name":"read","description":"SDK read callback","parameters":{"type":"object"}}]});
    send(
        &mut observer_writer,
        json!({"type":"configure_tools","id":22,"tools":tools}),
    )
    .await;
    let ack = until(&mut observer_reader, |e| {
        matches!(
            e,
            ServerEvent::Ack { id: 22 } | ServerEvent::Error { id: 22, .. }
        )
    })
    .await;
    assert!(
        matches!(ack, ServerEvent::Ack { .. }),
        "detach must release owner: {ack:?}"
    );

    // Switching the owner to B must leave A unavailable, not route A's
    // callback to B. The first client keeps A's Agent alive throughout.
    let mut other_session =
        crate::session::Session::create_with_id("sdk_other_session".into(), None, None);
    other_session.working_dir = Some(home._home.path().to_string_lossy().into_owned());
    // An existing session, not an empty panel: empty untitled sessions are
    // never written to disk and get a 30s reconnect grace on disconnect.
    other_session.title = Some("sdk other session".into());
    for index in 0..8 {
        other_session.append_stored_message(crate::session::StoredMessage {
            id: format!("history-{index}"),
            role: if index % 2 == 0 {
                crate::message::Role::User
            } else {
                crate::message::Role::Assistant
            },
            content: vec![ContentBlock::Text {
                text: format!("history {index}"),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
    }
    other_session.save().unwrap();
    assert!(crate::session::session_exists("sdk_other_session"));
    let other_registry = Registry::new(provider_template.clone()).await;
    // Publish like a restored runtime: live attach needs the canonical tool registry.
    sessions
        .register_new(
            "sdk_other_session".into(),
            Arc::new(Mutex::new(Agent::new_with_session(
                provider_template.clone(),
                other_registry,
                other_session,
                None,
            ))),
        )
        .await
        .unwrap();
    if identity_capability && terminal_race {
        // Exercise actual dispatch, not just the history handlers. A subsequent
        // Subscribe is authoritative and clears an earlier opt-in for legacy clients.
        let (history_task, history_stream) = connect();
        let (reader, mut writer) = history_stream.into_split();
        let mut reader = BufReader::new(reader);
        for recent in [None, Some(2), None, Some(3)] {
            let mut subscribe =
                json!({"type":"subscribe","id":101,"working_dir":home._home.path()});
            if let Some(size) = recent {
                // Deliberately stale prefix state must not leak into later requests.
                subscribe["history_base"] =
                    json!({"count":4,"fingerprint":123,"recent_messages":size});
            }
            send(&mut writer, subscribe).await;
            until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 101 })).await;
            send(
                &mut writer,
                json!({"type":"resume_session","id":102,"session_id":"sdk_other_session"}),
            )
            .await;
            let event = until(&mut reader, |e| {
                matches!(e, ServerEvent::History { id: 102, .. })
            })
            .await;
            let expected = recent.map_or(8, |size| size + 1);
            let ServerEvent::History {
                messages,
                messages_base_count,
                ..
            } = event
            else {
                unreachable!()
            };
            assert_eq!(messages.len(), expected, "resume recent={recent:?}");
            assert_eq!(messages_base_count, None);
            assert_eq!(messages.last().unwrap().content, "history 7");
            until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 102 })).await;
            send(&mut writer, json!({"type":"get_history","id":103})).await;
            let event = until(&mut reader, |e| {
                matches!(e, ServerEvent::History { id: 103, .. })
            })
            .await;
            let ServerEvent::History {
                messages,
                messages_base_count,
                ..
            } = event
            else {
                unreachable!()
            };
            assert_eq!(messages.len(), expected, "get_history recent={recent:?}");
            assert_eq!(messages_base_count, None);
        }
        drop(writer);
        drop(reader);
        tokio::time::timeout(Duration::from_secs(10), history_task)
            .await
            .expect("history client disconnect")
            .unwrap()
            .unwrap();
    }
    send(
        &mut observer_writer,
        json!({"type":"resume_session","id":23,"session_id":"sdk_other_session"}),
    )
    .await;
    until(&mut observer_reader, |e| {
        matches!(e, ServerEvent::Done { id: 23 })
    })
    .await;
    send(
        &mut client_writer,
        json!({"type":"message","id":24,"content":"call read after owner switch"}),
    )
    .await;
    until(&mut client_reader, |e| {
        assert!(
            !matches!(e, ServerEvent::ToolCall { .. }),
            "disconnected owner must not receive callback"
        );
        matches!(e, ServerEvent::Done { id: 24 })
    })
    .await;
    send(&mut observer_writer, json!({"type":"list_tools","id":25})).await;
    until(&mut observer_reader, |e| {
        assert!(
            !matches!(e, ServerEvent::ToolCall { .. }),
            "A callback must never reach B's owner connection"
        );
        matches!(e, ServerEvent::Tools { id: 25, .. })
    })
    .await;

    // A new owner can configure retained A after the prior owner switches.
    send(
        &mut client_writer,
        json!({"type":"configure_tools","id":26,"tools":tools}),
    )
    .await;
    let ack = until(&mut client_reader, |e| {
        matches!(
            e,
            ServerEvent::Ack { id: 26 } | ServerEvent::Error { id: 26, .. }
        )
    })
    .await;
    assert!(
        matches!(ack, ServerEvent::Ack { .. }),
        "session switch must release owner: {ack:?}"
    );
    send(
        &mut client_writer,
        json!({"type":"message","id":7,"content":"call read again"}),
    )
    .await;
    let event = until(&mut client_reader, |e| {
        matches!(e, ServerEvent::ToolCall { .. })
    })
    .await;
    assert!(matches!(event, ServerEvent::ToolCall { session_id, .. } if session_id == session_a));
    drop(observer_writer);
    drop(observer_reader);
    tokio::time::timeout(Duration::from_secs(5), observer_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    // Disconnect with a pending callback must not wait for the 120s deadline.
    drop(client_writer);
    drop(client_reader);
    tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// The provider can change between the dispatcher's unlocked wake check and
/// the turn claim; the recheck under the agent lock still ends the wake.
async fn wake_test_agent(session_id: &str) -> Arc<Mutex<Agent>> {
    // Any model call fails, so a turn would end in an Error, not Done.
    let provider: Arc<dyn Provider> = Arc::new(super::UsageLimitedStreamProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )))
}

/// Forward wake `token` as a client message; returns its terminal event and
/// whether a turn started.
async fn start_wake(agent: &Arc<Mutex<Agent>>, id: u64, token: &str) -> (ServerEvent, bool) {
    start_wake_as(agent, id, token, false).await
}

/// `member`: the session is a headless swarm member, so queued work drains.
async fn start_wake_as(
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    token: &str,
    member: bool,
) -> (ServerEvent, bool) {
    let wake = format!(
        "{} (wake {token})",
        jcode_message_types::PROVIDER_WAKE_MESSAGE
    );
    start_message_as(agent, id, wake, None, member, None, None).await
}

/// Send `content` as a client message, optionally on a lease the caller took
/// over from a cancelled retry.
async fn start_message_as(
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    content: String,
    active_skill: Option<String>,
    member: bool,
    claimed: Option<crate::agent::TurnLease>,
    replacement: Option<crate::server::usage_limit_resume::Replacement>,
) -> (ServerEvent, bool) {
    let session_id = agent.lock().await.session_id().to_string();
    start_message_in(
        &session_id,
        agent,
        id,
        content,
        active_skill,
        member,
        claimed,
        replacement,
    )
    .await
}

/// [`start_message_as`] for a known session, so the agent may already be held.
#[allow(clippy::too_many_arguments)]
async fn start_message_in(
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    content: String,
    active_skill: Option<String>,
    member: bool,
    claimed: Option<crate::agent::TurnLease>,
    replacement: Option<crate::server::usage_limit_resume::Replacement>,
) -> (ServerEvent, bool) {
    let session_id = session_id.to_string();
    let (client_tx, mut client_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    if member {
        swarm_members.write().await.insert(
            session_id.clone(),
            SwarmMember {
                session_id: session_id.clone(),
                event_tx: mpsc::unbounded_channel().0,
                event_txs: HashMap::new(),
                working_dir: None,
                swarm_id: None,
                swarm_enabled: false,
                status: "ready".into(),
                detail: None,
                task_label: None,
                friendly_name: None,
                report_back_to_session_id: None,
                latest_completion_report: None,
                role: "agent".into(),
                joined_at: std::time::Instant::now(),
                last_status_change: std::time::Instant::now(),
                is_headless: true,
                output_tail: None,
                todo_progress: None,
                todo_items: Vec::new(),
                runtime: Default::default(),
            },
        );
    }
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (processing_done_tx, _processing_done_rx) = mpsc::unbounded_channel();
    let (mut processing, mut message_id, mut processing_session, mut task) =
        (false, None, None, None);
    start_processing_message_with_lease(
        &SessionAgents::default(),
        None,
        ProcessingMessage {
            inline_html: false,
            id,
            jarvis_voice: false,
            server_failover: false,
            content,
            images: Vec::new(),
            system_reminder: None,
            active_skill,
        },
        &session_id,
        &mut ProcessingState {
            client_is_processing: &mut processing,
            message_id: &mut message_id,
            session_id: &mut processing_session,
            task: &mut task,
        },
        agent,
        &client_tx,
        &processing_done_tx,
        Vec::new(),
        &SwarmStatusRefs {
            members: &swarm_members,
            swarms_by_id: &swarms_by_id,
            event_history: &event_history,
            event_counter: &event_counter,
            event_tx: &swarm_event_tx,
        },
        claimed,
        replacement,
    )
    .await;
    let event = tokio::time::timeout(Duration::from_secs(5), client_rx.recv())
        .await
        .expect("terminal event")
        .expect("channel open");
    (event, task.is_some() || processing)
}

/// A replacement prompt the daemon rejects (an unknown skill) still drains
/// what the cancelled retry left queued, after letting go of its guard.
#[path = "client_lifecycle_wake_tests.rs"]
mod wake_tests;
