// Purpose: Check live and persisted history, panel capabilities, turn watermarks and mutex lifetime over streams.
// Invariants: Keep the original guard through capture, release before writing and send identity state before negotiated history.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: futures [test]
// ├── external: serde [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn handle_get_history_falls_back_to_persisted_snapshot_when_agent_is_busy() {
    for tier in [Some("priority"), Some("flex"), None] {
        assert_history_service_tier_and_pdf_capability(tier, true, false, false).await;
    }
}

#[tokio::test]
async fn pdf_panels_history_capability_covers_live_and_persisted_paths() {
    for busy in [false, true] {
        for supports_pdf_panels in [false, true] {
            assert_history_service_tier_and_pdf_capability(None, busy, supports_pdf_panels, false)
                .await;
        }
    }
}

#[tokio::test]
async fn handle_get_history_uses_live_snapshot_when_agent_is_available() {
    assert_history_service_tier_and_pdf_capability(None, false, false, false).await;
}

#[tokio::test]
async fn history_guard_survives_racing_turn_and_is_released_before_write() {
    assert_history_service_tier_and_pdf_capability(None, false, false, true).await;
}

#[expect(
    clippy::await_holding_lock,
    reason = "test intentionally keeps the agent busy lock held to exercise persisted-history fallback"
)]
async fn assert_history_service_tier_and_pdf_capability(
    tier: Option<&'static str>,
    busy: bool,
    supports_pdf_panels: bool,
    racing_turn: bool,
) {
    let _guard = crate::storage::lock_test_env();
    crate::bus::reset_models_updated_publish_state_for_tests();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let session_id = "session_busy_history_fallback";
    let mut session = crate::session::Session::create_with_id(
        session_id.to_string(),
        None,
        Some("busy fallback".to_string()),
    );
    session.model = Some("mock-model".to_string());
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg-busy-fallback".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "persisted fallback history".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save session");

    let pdf_path = temp_home.path().join("report.pdf");
    std::fs::write(&pdf_path, b"%PDF-1.4\n%%EOF").unwrap();
    let original_panel =
        crate::side_panel::load_file(session_id, "report", Some("Report"), &pdf_path, true)
            .unwrap();

    let provider: Arc<dyn Provider> = Arc::new(MockProvider(tier));
    let registry = Registry::empty();
    let mut live_session = session.clone();
    live_session.title = Some("live agent".to_string());
    live_session.messages[0].content = vec![crate::message::ContentBlock::Text {
        text: "live unsaved history".to_string(),
        cache_control: None,
    }]
    .into();
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider.clone(),
        registry,
        live_session,
        None,
    )));
    // Agent construction persists its session. Force a full snapshot of the
    // older transcript rather than a metadata-only journal update.
    session.replace_messages(session.messages.clone());
    session.save().expect("restore persisted history snapshot");
    let busy_guard = if busy { Some(agent.lock().await) } else { None };

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.to_string(), Arc::clone(&agent))]),
    ));
    let client_connections = Arc::new(RwLock::new(HashMap::<String, ClientConnectionInfo>::new()));
    let client_count = Arc::new(RwLock::new(1usize));

    let (stream_a, mut stream_b) = crate::transport::stream_pair().expect("stream pair");
    let (_reader_a, writer_a) = stream_a.into_split();
    let writer = Arc::new(Mutex::new(writer_a));

    if racing_turn {
        // Reproduce the exact decision/preparation boundary without scheduler
        // timing: a turn queues after the successful nonblocking acquisition.
        let history_guard = agent.try_lock().expect("idle agent fast path");
        let turn = agent.lock();
        tokio::pin!(turn);
        assert!(futures::poll!(&mut turn).is_pending());

        // Socket backpressure lets us inspect the lock lifetime after snapshot
        // preparation, while the history request is still in flight.
        let writer_guard = writer.lock().await;
        let history = super::super::send_history_with_guard(
            42,
            session_id,
            history_guard,
            &sessions,
            &client_count,
            &writer,
            "server-name",
            "🔥",
            None,
            None,
            super::super::HistoryPayloadMode::Full,
            true,
            supports_pdf_panels,
            false,
            None,
        );
        tokio::pin!(history);
        assert!(futures::poll!(&mut history).is_pending());
        let turn_guard = match futures::poll!(&mut turn) {
            std::task::Poll::Ready(guard) => guard,
            std::task::Poll::Pending => panic!("snapshot must release agent before socket write"),
        };
        drop(writer_guard);
        tokio::time::timeout(std::time::Duration::from_secs(2), &mut history)
            .await
            .expect("history must not reacquire the racing turn's lock")
            .expect("write live history");
        drop(turn_guard);
    } else {
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            handle_get_history(
                42,
                session_id,
                busy,
                &agent,
                &provider,
                &sessions,
                &client_connections,
                &client_count,
                &writer,
                "server-name",
                "🔥",
                None,
                supports_pdf_panels,
                false,
                None,
            ),
        )
        .await
        .expect("history must complete without waiting for the held turn lock")
        .expect("history should be written");
    }

    drop(busy_guard);
    drop(writer);

    let mut bytes = Vec::new();
    stream_b
        .read_to_end(&mut bytes)
        .await
        .expect("read history event bytes");
    let mut cursor = std::io::Cursor::new(bytes);
    let mut line = String::new();
    cursor.read_line(&mut line).expect("read first line");
    let event: crate::protocol::ServerEvent =
        serde_json::from_str(line.trim()).expect("decode history event");

    if !supports_pdf_panels {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum LegacyFormat {
            Markdown,
        }
        #[derive(serde::Deserialize)]
        struct LegacyPage {
            format: LegacyFormat,
        }
        #[derive(serde::Deserialize)]
        struct LegacySnapshot {
            pages: Vec<LegacyPage>,
        }
        #[derive(serde::Deserialize)]
        struct LegacyHistory {
            messages: Vec<serde_json::Value>,
            side_panel: LegacySnapshot,
        }
        let legacy: LegacyHistory = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(legacy.messages.len(), 1);
        assert!(matches!(
            legacy.side_panel.pages[0].format,
            LegacyFormat::Markdown
        ));
        assert!(!line.contains("pdf_data"));
    }

    match event {
        crate::protocol::ServerEvent::History {
            id,
            session_id: returned_session_id,
            messages,
            activity,
            service_tier,
            available_service_tiers,
            side_panel,
            provider_oauth_account_label,
            ..
        } => {
            assert_eq!(id, 42);
            assert_eq!(
                provider_oauth_account_label.as_deref(),
                tier.map(|_| "daemon-work")
            );
            assert_eq!(returned_session_id, session_id);
            assert_eq!(messages.len(), 1);
            assert_eq!(
                messages[0].content,
                if busy {
                    "persisted fallback history"
                } else {
                    "live unsaved history"
                }
            );
            assert_eq!(service_tier.as_deref(), tier);
            assert_eq!(
                available_service_tiers,
                Some(if tier.is_some() {
                    vec!["priority".to_string(), "flex".to_string()]
                } else {
                    Vec::new()
                })
            );
            assert_eq!(
                side_panel,
                super::super::super::client_writer::side_panel_for_client(
                    original_panel.clone(),
                    supports_pdf_panels,
                )
            );
            // Wire projection must not alter shared persisted PDF state.
            assert_eq!(
                crate::side_panel::snapshot_for_session(session_id).unwrap(),
                original_panel
            );
            if busy {
                let activity = activity.expect("fallback activity snapshot");
                assert!(activity.is_processing);
            }
        }
        other => panic!("expected history event, got {:?}", other),
    }

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "serialize test storage and intentionally keep Agent busy"
)]
async fn turn_identity_busy_history_bootstraps_active_turn_and_idle_watermark() {
    let _env_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());
    let session_id = "session_identity_busy_history";
    let provider: Arc<dyn Provider> = Arc::new(MockProvider(None));
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider.clone(),
        Registry::empty(),
        crate::session::Session::create_with_id(session_id.into(), None, None),
        None,
    )));
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.to_string(), agent.clone())]),
    ));
    let connections = Arc::new(RwLock::new(HashMap::new()));
    let count = Arc::new(RwLock::new(1));
    let (stream, mut peer) = crate::transport::stream_pair().unwrap();
    let (_, write_half) = stream.into_split();
    let writer = Arc::new(Mutex::new(write_half));
    let busy = agent.lock().await;
    let lease = busy.claim_server_turn().unwrap();
    let expected = lease.identity().clone();
    let request = || {
        handle_get_history(
            1,
            session_id,
            true,
            &agent,
            &provider,
            &sessions,
            &connections,
            &count,
            &writer,
            "test",
            "test",
            None,
            false,
            true,
            None,
        )
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), request())
        .await
        .unwrap()
        .unwrap();
    // The same turn parked, then taken up again by its runner.
    let mut wait = crate::server::usage_limit_resume::ResumeState {
        session_id: session_id.into(),
        generation: "g".into(),
        resume_at: chrono::Utc::now() + chrono::Duration::seconds(600),
        quota_resumes_used: 1,
        overload_resumes_used: 0,
        kind: crate::server::usage_limit_resume::ResumeKind::UsageLimit,
        system_reminder: None,
        in_flight: false,
        transcript: None,
        ran_tools: Some(false),
        open_calls: None,
        margin: Default::default(),
        terminal: false,
    };
    for in_flight in [false, true] {
        wait.in_flight = in_flight;
        let expected = in_flight.then_some("g");
        let _ticket =
            crate::server::usage_limit_resume::register_durable_resume(&wait, expected).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), request())
            .await
            .unwrap()
            .unwrap();
    }
    drop(lease);
    tokio::time::timeout(std::time::Duration::from_secs(2), request())
        .await
        .unwrap()
        .unwrap();
    drop(busy);
    drop(writer);
    let mut bytes = Vec::new();
    peer.read_to_end(&mut bytes).await.unwrap();
    let mut events: Vec<crate::protocol::ServerEvent> = std::io::Cursor::new(bytes)
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect();
    // Only the parked attach says that the active turn waits, and how long.
    let parked: Vec<_> = events
        .extract_if(.., |event| {
            matches!(event, crate::protocol::ServerEvent::TurnEvent { .. })
        })
        .collect();
    let [
        crate::protocol::ServerEvent::TurnEvent {
            identity, event, ..
        },
    ] = &parked[..]
    else {
        panic!("expected one parked report: {parked:?}")
    };
    assert_eq!(identity, &expected);
    assert!(
        matches!(**event, crate::protocol::ServerEvent::Error { server_resumes: true, retry_after_secs: Some(secs), .. } if (590..=600).contains(&secs)),
        "{event:?}"
    );
    events.drain(2..6);
    assert_eq!(events.len(), 4);
    assert!(
        matches!(&events[0], crate::protocol::ServerEvent::TurnState { runtime_generation, turn_id: Some(id), latest_turn_id, .. }
        if runtime_generation == &expected.runtime_generation && *id == expected.turn_id && *latest_turn_id == expected.turn_id)
    );
    assert!(matches!(
        &events[1],
        crate::protocol::ServerEvent::History { .. }
    ));
    assert!(
        matches!(&events[2], crate::protocol::ServerEvent::TurnState { runtime_generation, turn_id: None, latest_turn_id, .. }
        if runtime_generation == &expected.runtime_generation && *latest_turn_id == expected.turn_id)
    );
    assert!(matches!(
        &events[3],
        crate::protocol::ServerEvent::History { .. }
    ));
    if let Some(home) = prev_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
