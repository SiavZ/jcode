// Purpose: Check attachment delivery, fallback channels and live tool, output and todo projections.
// Invariants: Deliver once per live attachment and clear obsolete activity between turns. Keep the benchmark ignored by default.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_tests/fanout.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/live_status.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn swarm_status_reaches_attachments_and_headless_fallback_once() {
    let (mut attached, mut stale_rx) = swarm_member("attached", "agent", false);
    stale_rx.close();
    let (one, mut one_rx) = mpsc::unbounded_channel();
    let (two, mut two_rx) = mpsc::unbounded_channel();
    let (closed, closed_rx) = mpsc::unbounded_channel();
    drop(closed_rx);
    attached.event_txs = HashMap::from([
        ("one".into(), one),
        ("two".into(), two),
        ("closed".into(), closed),
    ]);
    let (headless, mut headless_rx) = swarm_member("headless", "agent", true);
    let (dead, dead_rx) = swarm_member("dead", "agent", true);
    drop(dead_rx);
    let members = Arc::new(RwLock::new(HashMap::from([
        ("attached".into(), attached),
        ("headless".into(), headless),
        ("dead".into(), dead),
    ])));
    super::super::broadcast_swarm_status_now(
        vec!["attached".into(), "headless".into(), "dead".into()],
        &members,
    )
    .await;
    for rx in [&mut one_rx, &mut two_rx, &mut headless_rx] {
        let ServerEvent::SwarmStatus { members } = rx.try_recv().unwrap() else {
            panic!("expected swarm status");
        };
        assert_eq!(members.len(), 3, "disconnected members stay in snapshot");
        let attached = members.iter().find(|m| m.session_id == "attached").unwrap();
        assert_eq!(attached.live_attachments, Some(2));
        assert!(rx.try_recv().is_err(), "exactly one event per queue");
    }
    assert!(stale_rx.try_recv().is_err());
    assert_eq!(members.read().await["attached"].event_txs.len(), 2);
}

#[tokio::test]
#[ignore = "comparative swarm payload benchmark, run with --ignored --nocapture"]
async fn benchmark_swarm_payload_fanout() {
    use std::hint::black_box;
    let (mut member, mut rx) = swarm_member("payload", "agent", true);
    member.output_tail = Some("recent streamed output\n".repeat(180));
    let mut fixture = HashMap::new();
    for index in 0..32 {
        let mut member = member.clone();
        member.session_id = format!("payload-{index}");
        fixture.insert(member.session_id.clone(), member);
    }
    let ids = fixture.keys().cloned().collect();
    let fixture = Arc::new(RwLock::new(fixture));
    super::super::broadcast_swarm_status_now(ids, &fixture).await;
    let payload = rx.recv().await.unwrap();
    // Every fixture member shares this queue, so discard the other copies.
    while rx.try_recv().is_ok() {}
    let bytes = serde_json::to_vec(&payload).unwrap().len();
    for live in [1, 4] {
        let mut targets = Vec::new();
        let mut receivers = Vec::new();
        for index in 0..64 {
            let (tx, rx) = mpsc::unbounded_channel();
            targets.push(tx);
            if index < live {
                receivers.push(rx);
            }
        }
        let mut times = Vec::new();
        for optimized in [false, true] {
            let start = Instant::now();
            for _ in 0..100 {
                // Both paths pay the same cost to supply an owned input.
                let event = payload.clone();
                let delivered = if optimized {
                    super::super::super::state::send_event_to_targets(&targets, event)
                } else {
                    let mut delivered = 0;
                    for tx in &targets {
                        // Previous broadcast cloned once per session, then
                        // generic fanout cloned again into its single queue.
                        let session_event = event.clone();
                        delivered += usize::from(tx.send(session_event.clone()).is_ok());
                    }
                    delivered
                };
                assert_eq!(delivered, live);
                for rx in &mut receivers {
                    let event = rx.try_recv().unwrap();
                    assert!(
                        matches!(&event, ServerEvent::SwarmStatus { members } if members.len() == 32)
                    );
                    black_box(event);
                    assert!(rx.try_recv().is_err());
                }
            }
            times.push(start.elapsed());
        }
        eprintln!(
            "swarm delivery: payload_bytes={bytes} sessions=64 live={live} iterations=100 baseline={:?} optimized={:?} speedup={:.2}x (queue/payload work only)",
            times[0],
            times[1],
            times[0].as_secs_f64() / times[1].as_secs_f64()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn live_status_fanout_projects_worker_events_into_broadcast() {
    let sid = "live-status-projection-worker";
    let (worker, mut rx) = swarm_member(sid, "agent", true);
    let members = Arc::new(RwLock::new(HashMap::from([(sid.to_string(), worker)])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".into(),
        HashSet::from([sid.to_string()]),
    )])));
    update_member_status(sid, "running", None, &members, &swarms, None, None, None).await;
    for event in [
        ServerEvent::ConnectionType {
            cache: None,
            connection: "sse".into(),
        },
        ServerEvent::ConnectionPhase {
            phase: "streaming".into(),
        },
        ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 123,
            output: 45,
            cache_read_input: Some(999),
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
        ServerEvent::ToolStart {
            id: "call".into(),
            name: "bash".into(),
        },
        ServerEvent::ToolInput {
            id: Some("call".into()),
            delta: r#"{"intent":"Check telemetry"}"#.into(),
        },
        ServerEvent::ToolExec {
            id: "call".into(),
            name: "bash".into(),
        },
    ] {
        super::super::super::fanout_session_event(&members, sid, event).await;
    }
    super::super::broadcast_swarm_status_now(vec![sid.into()], &members).await;
    let mut projected = None;
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::SwarmStatus { members } = event {
            projected = members[0].runtime.live_status.clone();
        }
    }
    let live = projected.expect("live status included in actual wire event");
    assert_eq!(live.phase, "running_tool");
    assert_eq!(live.input_tokens, Some(123));
    assert_eq!(live.output_tokens, Some(45));
    assert_eq!(live.connection_type.as_deref(), Some("sse"));
    assert_eq!(live.tool_intent.as_deref(), Some("Check telemetry"));
    let monitor = tokio::spawn(super::super::monitor_wait_status(
        members.clone(),
        swarms.clone(),
    ));
    // Consume the initial timer snapshot, then require a usage transition
    // to publish before the next one-second refresh.
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    super::super::super::fanout_session_event(
        &members,
        sid,
        ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 124,
            output: 46,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
    )
    .await;
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            if let Some(ServerEvent::SwarmStatus { members }) = rx.recv().await
                && members[0]
                    .runtime
                    .live_status
                    .as_ref()
                    .and_then(|s| s.input_tokens)
                    == Some(124)
            {
                break;
            }
        }
    })
    .await
    .expect("usage change broadcasts immediately rather than waiting for heartbeat");
    monitor.abort();
    update_member_status(
        sid,
        "stopped",
        Some("User requested stop".into()),
        &members,
        &swarms,
        None,
        None,
        None,
    )
    .await;
    let stopped = super::super::super::live_status::snapshot(sid).unwrap();
    assert_eq!(stopped.phase, "stopped");
    assert_eq!(stopped.stop_reason.as_deref(), Some("User requested stop"));
    assert!(stopped.tool_name.is_none());
    update_member_status(
        sid,
        "stopped",
        Some("Owner intervention needed".into()),
        &members,
        &swarms,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(
        super::super::super::live_status::snapshot(sid)
            .unwrap()
            .stop_reason
            .as_deref(),
        Some("Owner intervention needed")
    );
    // Late queued events cannot revive the finished turn.
    super::super::super::fanout_session_event(
        &members,
        sid,
        ServerEvent::TextDelta {
            text: "late".into(),
        },
    )
    .await;
    assert_eq!(
        super::super::super::live_status::snapshot(sid)
            .unwrap()
            .phase,
        "stopped"
    );
    super::super::super::live_status::begin(sid);
    let restarted = super::super::super::live_status::snapshot(sid).unwrap();
    assert!(restarted.connection_type.is_none());
    assert!(restarted.input_tokens.is_none());
    let mut todos = crate::bus::TodoEvent {
        session_id: sid.into(),
        todos: vec![crate::todo::TodoItem {
            id: "login".into(),
            content: "Authenticate".into(),
            status: "pending".into(),
            requires_user_auth: Some(crate::todo::TodoUserAuth {
                reason: "Required data is permanently unavailable".into(),
            }),
            ..Default::default()
        }],
    };
    super::super::super::background_tasks::dispatch_swarm_todo_progress(&todos, &members, &swarms)
        .await;
    update_member_status(sid, "ready", None, &members, &swarms, None, None, None).await;
    super::super::broadcast_swarm_status_now(vec![sid.into()], &members).await;
    let latest = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|event| match event {
            ServerEvent::SwarmStatus { members } => Some(members[0].runtime.clone()),
            _ => None,
        })
        .last()
        .unwrap();
    assert!(
        latest
            .wait_reason
            .as_deref()
            .unwrap()
            .contains("Required data is permanently unavailable")
    );
    assert_eq!(latest.todo_statuses, vec!["requires_user_auth"]);
    todos.todos.push(crate::todo::TodoItem {
        id: "independent".into(),
        content: "Run tests".into(),
        status: "in_progress".into(),
        ..Default::default()
    });
    super::super::super::background_tasks::dispatch_swarm_todo_progress(&todos, &members, &swarms)
        .await;
    update_member_status(sid, "running", None, &members, &swarms, None, None, None).await;
    super::super::broadcast_swarm_status_now(vec![sid.into()], &members).await;
    let latest = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|event| match event {
            ServerEvent::SwarmStatus { members } => Some(members[0].runtime.clone()),
            _ => None,
        })
        .last()
        .unwrap();
    assert!(latest.wait_reason.is_none());
    assert_eq!(latest.live_status.unwrap().phase, "sending");
    super::super::super::live_status::forget(sid);
}
