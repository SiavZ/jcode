// Purpose: Exercise selected agent reservations, callback draining and the Unix control socket.
// Invariants: An unrelated turn may continue. A busy selected session or unscoped callback must prevent unsafe admission.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

struct IdleProvider;

#[async_trait::async_trait]
impl crate::provider::Provider for IdleProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        anyhow::bail!("transfer must never call a model")
    }
    fn name(&self) -> &str {
        "mock"
    }
    fn fork(&self) -> Arc<dyn crate::provider::Provider> {
        Arc::new(Self)
    }
}

#[tokio::test]
async fn live_agents_are_reserved_together_then_only_selected_agents_evicted() {
    let _home = TestHome::new();
    let sessions = agents();
    let state = state();
    let gate = crate::runtime_activity::ActivityGate::default();
    let make_agent = |id: &str| {
        Arc::new(tokio::sync::Mutex::new(
            crate::agent::Agent::new_with_session(
                Arc::new(IdleProvider),
                crate::tool::Registry::empty(),
                save_session(id, 0),
                None,
            ),
        ))
    };
    let one = make_agent("one");
    let two = make_agent("two");
    let unrelated = make_agent("unrelated");
    for (id, agent) in [
        ("one".into(), one.clone()),
        ("two".into(), two.clone()),
        ("unrelated".into(), unrelated.clone()),
    ] {
        sessions.register_new(id, agent).await.unwrap();
    }
    let raw = handle_with_gate(
        "group_transfer:inspect:{\"session_ids\":[\"one\",\"two\"]}",
        &sessions,
        &state,
        &gate,
    )
    .await
    .unwrap()
    .unwrap();
    let mut expected: GroupTransferBundle = serde_json::from_str(&raw).unwrap();
    expected.destination_host = "cloud".into();
    let command = format!(
        "group_transfer:prepare:{}",
        serde_json::json!({"session_ids":["one","two"],"destination_host":"cloud","expected":expected})
    );
    let busy = two.lock().await;
    assert!(
        handle_with_gate(&command, &sessions, &state, &gate)
            .await
            .unwrap_err()
            .to_string()
            .contains("busy")
    );
    assert!(
        storage::read_session_lease("one").is_none(),
        "a later busy worker must not leave earlier members fenced"
    );
    assert!(
        one.try_lock().is_ok(),
        "failed reservation must release earlier agents"
    );
    drop(busy);
    handle_with_gate(&command, &sessions, &state, &gate)
        .await
        .unwrap();
    assert_eq!(sessions.read().await.len(), 1);
    assert!(sessions.read().await.contains_key("unrelated"));
    assert!(one.lock().await.ensure_session_lease().is_err());
    assert!(two.lock().await.ensure_session_lease().is_err());
    assert!(unrelated.lock().await.ensure_session_lease().is_ok());
}

#[tokio::test]
async fn admission_waits_for_selected_and_unscoped_drain_without_bypassing_work() {
    use std::time::Duration;
    let gate = crate::runtime_activity::ActivityGate::default();
    let ids = BTreeSet::from(["selected".to_owned()]);
    let _unrelated = gate.try_enter_session("unrelated").unwrap();
    for action in ["inspect", "prepare"] {
        for unscoped in [false, true] {
            let busy = if unscoped {
                gate.try_enter_global().unwrap()
            } else {
                gate.try_enter_session("selected").unwrap()
            };
            let wait = admit_transfer(&gate, &ids, action, Duration::from_secs(1));
            tokio::pin!(wait);
            tokio::select! {
                _ = &mut wait => panic!("admitted before outstanding work drained"),
                _ = tokio::time::sleep(Duration::from_millis(35)) => {}
            }
            drop(busy);
            let fence = wait.await.expect("drained work should admit the transfer");
            assert!(gate.try_enter_session("selected").is_err());
            assert!(gate.try_enter_global().is_err());
            assert!(gate.try_enter_session("unrelated").is_ok());
            drop(fence);
        }
    }
}

#[tokio::test]
async fn admission_timeout_keeps_real_work_busy_and_does_not_leave_a_fence() {
    use std::time::Duration;
    let gate = crate::runtime_activity::ActivityGate::default();
    let ids = BTreeSet::from(["selected".to_owned()]);
    for unscoped in [false, true] {
        let busy = if unscoped {
            gate.try_enter_global().unwrap()
        } else {
            gate.try_enter_session("selected").unwrap()
        };
        for action in [
            "inspect",
            "prepare",
            "abort",
            "reserve",
            "import",
            "check_import",
        ] {
            assert!(
                admit_transfer(&gate, &ids, action, Duration::from_millis(30))
                    .await
                    .is_none()
            );
            assert!(
                gate.try_enter_session("selected").is_ok(),
                "no fence on failed admission"
            );
        }
        drop(busy);
        assert!(
            admit_transfer(&gate, &ids, "inspect", Duration::ZERO)
                .await
                .is_some()
        );
    }
}

#[tokio::test]
async fn scoped_admission_allows_unrelated_turn_but_rejects_any_selected_swarm_callback() {
    let _home = TestHome::new();
    let sessions = agents();
    let state = state();
    let gate = Arc::new(crate::runtime_activity::ActivityGate::default());
    let selected = bundle(
        vec![swarm("selected", &["leader", "worker"])],
        &["leader", "worker"],
    );
    for id in ["leader", "worker"] {
        save_session(id, 1);
        inbound_lease(id, 1);
    }
    import_bundle(&selected, &sessions, &state).await.unwrap();
    for id in ["leader", "worker"] {
        storage::remove_session_lease(id);
    }
    let unrelated = gate.try_enter_session("unrelated").unwrap();
    let inspect = "group_transfer:inspect:{\"session_ids\":[\"worker\"]}";
    let raw = handle_with_gate(inspect, &sessions, &state, &gate)
        .await
        .unwrap()
        .unwrap();
    let mut expected: GroupTransferBundle = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        expected.sessions.len(),
        2,
        "selecting a worker includes its coordinator"
    );
    expected.destination_host = "cloud".into();
    let prepare = format!(
        "group_transfer:prepare:{}",
        serde_json::json!({
            "session_ids": ["worker"], "destination_host": "cloud", "expected": expected,
        })
    );
    // The originating turn has finished. Its detached callback alone must
    // exclude both inspection and prepare of the entire selected swarm.
    let callback_gate = gate.clone();
    let (callback,) = gate
        .spawn_session("leader", async move {
            (callback_gate.spawn(std::future::pending::<()>()).unwrap(),)
        })
        .unwrap()
        .await
        .unwrap();
    for command in [inspect, prepare.as_str()] {
        let error = handle_with_gate(command, &sessions, &state, &gate)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("idle_admission"), "{error:#}");
        assert!(storage::read_session_lease("leader").is_none());
        assert!(storage::read_session_lease("worker").is_none());
    }
    callback.abort();
    let _ = callback.await;
    handle_with_gate(&prepare, &sessions, &state, &gate)
        .await
        .unwrap();
    assert_eq!(
        storage::read_session_lease("leader")
            .unwrap()
            .away_host
            .as_deref(),
        Some("cloud")
    );
    assert_eq!(
        storage::read_session_lease("worker")
            .unwrap()
            .away_host
            .as_deref(),
        Some("cloud")
    );
    assert!(gate.try_idle().is_none(), "unrelated turn remains running");
    drop(unrelated);
}

#[tokio::test]
async fn scoped_bus_callback_reserves_until_dispatch_and_rechecks_ownership_after_fence() {
    let _home = TestHome::new();
    save_session("selected", 0);
    let bus = crate::bus::Bus::new_isolated_for_tests();
    let mut receiver = bus.subscribe_runtime();
    let event = crate::bus::BusEvent::SwarmAwaitCompleted(crate::bus::SwarmAwaitCompleted {
        session_id: "selected".into(),
        completed: true,
        summary: "done".into(),
        notification: "continue".into(),
        notify: true,
        wake: true,
    });
    let gate = crate::runtime_activity::global();
    let selected = BTreeSet::from(["selected".to_string()]);
    bus.publish(event.clone());
    assert!(
        gate.try_idle_sessions(&selected).is_none(),
        "publication reserves before receipt"
    );
    let delivery = receiver.recv().await.unwrap();
    assert!(
        gate.try_idle_sessions(&selected).is_none(),
        "receipt is not dispatch completion"
    );
    let unrelated = gate
        .try_idle_sessions(&BTreeSet::from(["unrelated".into()]))
        .unwrap();
    drop(unrelated);
    drop(delivery);
    let fence = gate.try_idle_sessions(&selected).unwrap();
    // A late publisher is queued, never blocks the synchronous producer, and
    // cannot dispatch while the selected session's transfer fence is held.
    bus.publish(event);
    let delivery = receiver.recv().await.unwrap();
    let mut admission =
        Box::pin(super::super::super::background_tasks::admit_runtime_delivery(&delivery.event));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), &mut admission)
            .await
            .is_err()
    );
    inbound_lease("selected", 1);
    drop(fence);
    assert!(
        admission.await.is_none(),
        "inbound/away ownership denies stale source callbacks"
    );
    drop(delivery);
    storage::remove_session_lease("selected");
    assert!(
        super::super::super::background_tasks::admit_runtime_delivery(
            &crate::bus::BusEvent::SwarmAwaitCompleted(crate::bus::SwarmAwaitCompleted {
                session_id: "selected".into(),
                completed: true,
                summary: "done".into(),
                notification: "continue".into(),
                notify: true,
                wake: true,
            })
        )
        .await
        .is_some()
    );
    let path = storage::session_leases_dir().unwrap().join("selected.json");
    std::fs::write(path, "not-json").unwrap();
    assert!(
        super::super::super::background_tasks::admit_runtime_delivery(
            &crate::bus::BusEvent::TodoUpdated(crate::bus::TodoEvent {
                session_id: "selected".into(),
                todos: vec![],
            })
        )
        .await
        .is_none(),
        "malformed ownership must fail closed"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn production_transport_inspect_prepare_abort_with_unrelated_active_session() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let _home = TestHome::new();
    save_session("selected", 0);
    let server = super::super::super::Server::new_with_name(
        Arc::new(IdleProvider),
        Some("scoped-transfer-test".into()),
    );
    let (client, stream) = tokio::net::UnixStream::pair().unwrap();
    let unrelated = crate::runtime_activity::global()
        .try_enter_session("unrelated")
        .unwrap();
    let handler = tokio::spawn(super::super::super::debug::handle_debug_client(
        stream,
        server.sessions,
        server.is_processing,
        server.session_id,
        server.provider,
        server.client_connections,
        server.swarm_state.members,
        server.swarm_state.swarms_by_id,
        server.shared_context,
        server.swarm_state.plans,
        server.swarm_state.coordinators,
        server.file_touch,
        server.channel_subscriptions,
        server.channel_subscriptions_by_session,
        server.client_debug_state,
        server.client_debug_response_tx,
        server.debug_jobs,
        server.event_history,
        server.event_counter,
        server.swarm_event_tx,
        server.identity,
        std::time::Instant::now(),
        None,
        None,
        server.shutdown_signals,
        server.soft_interrupt_queues,
    ));
    let (reader, mut writer) = client.into_split();
    let mut reader = BufReader::new(reader);
    let mut expected = None;
    for id in 1..=3 {
        // Reproduce a terminal event reaching the client before the daemon's
        // selected turn/callback reservation has actually drained. Exercise
        // both bare inspect and the server-prefixed prepare route.
        let drain = (id <= 2).then(|| {
            let activity = crate::runtime_activity::global()
                .try_enter_session("selected")
                .unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                drop(activity);
            })
        });
        let command = match id {
            1 => "group_transfer:inspect:{\"session_ids\":[\"selected\"]}".to_string(),
            2 => format!(
                "server:group_transfer:prepare:{}",
                serde_json::json!({
                    "session_ids": ["selected"], "destination_host": "cloud", "expected": expected,
                })
            ),
            _ => format!(
                "group_transfer:abort:{}",
                serde_json::to_string(&expected).unwrap()
            ),
        };
        let request = serde_json::json!({"type":"debug_command", "id":id, "command":command});
        writer
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let mut line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            reader.read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        let response: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["type"], "debug_response", "{response}");
        assert_eq!(response["id"], id);
        assert_eq!(response["ok"], true, "{response}");
        if let Some(drain) = drain {
            drain.await.unwrap();
        }
        if id == 1 {
            let mut bundle: GroupTransferBundle =
                serde_json::from_str(response["output"].as_str().unwrap()).unwrap();
            bundle.destination_host = "cloud".into();
            expected = Some(bundle);
        } else if id == 2 {
            assert_eq!(
                storage::read_session_lease("selected")
                    .unwrap()
                    .away_host
                    .as_deref(),
                Some("cloud")
            );
        } else {
            assert!(storage::read_session_lease("selected").is_none());
        }
    }
    drop(unrelated);
    drop(writer);
    drop(reader);
    handler.await.unwrap().unwrap();
}
