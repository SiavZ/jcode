// Purpose: Verify tool acknowledgements, resume negotiation, account bootstrap and detached authentication notifications.
// Invariants: Use dummy streams for wire checks and keep the local quota timing probe opt-in.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend/controls.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts.rs
// ├── crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-tui/src/tui/backend/tests/controls.rs
// ├── crates/jcode-tui/src/tui/backend/tests/frames.rs
// ├── crates/jcode-tui/src/tui/backend_auth.rs
// ├── crates/jcode-tui/src/tui/backend_cloud.rs
// ├── crates/jcode-tui/src/tui/backend_protocol_io.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
use std::time::Duration;

#[tokio::test]
async fn local_tool_registration_requires_ack_and_rejection_allows_retry() {
    let mut remote = RemoteConnection::dummy();
    remote
        .configure_cloud_tools(Default::default())
        .await
        .unwrap();
    let first = remote.local_tools_request.unwrap().0;
    assert!(!remote.jarvis_tools_configured);
    assert_eq!(remote.finish_local_tools_request(first + 1, true), None);
    assert_eq!(remote.local_tools_request, Some((first, false)));
    assert_eq!(remote.finish_local_tools_request(first, false), Some(false));
    assert!(remote.local_tools_request.is_none());
    assert!(!remote.jarvis_tools_configured);
    remote
        .configure_cloud_tools(Default::default())
        .await
        .unwrap();
    let second = remote.local_tools_request.unwrap().0;
    assert_ne!(first, second);
    assert_eq!(remote.finish_local_tools_request(first, true), None);
    assert_eq!(remote.finish_local_tools_request(second, true), Some(false));
    assert!(remote.local_tools_request.is_none());
}

#[tokio::test]
async fn jarvis_session_switch_clears_old_tool_capability_before_resume() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.session_id = Some("old-jarvis-session".into());
    remote.jarvis_tools_configured = true;
    remote.resume_session("next-session").await.unwrap();
    assert!(!remote.jarvis_tools_configured);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let Request::ConfigureTools { tools, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("Expected capability cleanup before resume");
    };
    assert!(tools.custom.is_empty());
    assert!(tools.enabled.is_none());
    assert!(tools.disabled.is_empty());
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(
        matches!(serde_json::from_str::<Request>(&line).unwrap(), Request::ResumeSession { session_id, .. } if session_id == "next-session")
    );
}

#[tokio::test]
async fn jarvis_configuration_resets_only_when_session_changes() {
    let mut remote = RemoteConnection::dummy();
    remote.set_session_id("same-session".into());
    remote.jarvis_tools_configured = true;
    remote.set_session_id("same-session".into());
    assert!(remote.jarvis_tools_configured);
    remote.set_session_id("different-session".into());
    assert!(!remote.jarvis_tools_configured);
}

#[test]
fn recent_history_negotiation_preserves_local_verified_prefix() {
    let base = HistoryBase {
        count: 7,
        fingerprint: 123,
        images_fingerprint: Some(456),
        recent_messages: None,
    };
    let local = subscribe_history_base(Some(base), false).unwrap();
    assert_eq!(local.count, 7);
    assert_eq!(local.fingerprint, 123);
    let remote = subscribe_history_base(Some(base), true).unwrap();
    assert_eq!(remote.count, 0);
    assert_eq!(remote.recent_messages, Some(128));
    assert!(subscribe_history_base(None, false).is_none());
    assert_eq!(
        subscribe_history_base(None, true).unwrap().recent_messages,
        Some(128)
    );
}

#[tokio::test]
async fn recent_history_page_request_explicitly_selects_normal_transcript() {
    let mut remote = RemoteConnection::dummy();
    let id = remote.get_compacted_history(192, true).await.unwrap();
    let peer = remote._dummy_peer.as_ref().unwrap();
    peer.readable().await.unwrap();
    let mut bytes = [0; 256];
    let count = peer.try_read(&mut bytes).unwrap();
    assert!(
        matches!(serde_json::from_slice::<Request>(&bytes[..count]).unwrap(),
        Request::GetCompactedHistory { id: actual, visible_messages: 192, recent_history: true } if actual == id)
    );
}

#[tokio::test]
async fn slow_usage_hydration_does_not_block_subscribe_or_async_runtime() {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let hydration = RemoteConnection::spawn_usage_hydration(move || {
        started_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        false
    });
    started_rx.await.unwrap();
    let remote = RemoteConnection::dummy();
    let peer = remote._dummy_peer.as_ref().unwrap();
    let start = Instant::now();
    let result = tokio::time::timeout(Duration::from_millis(250), async {
        remote
            .send_request(Request::GetHistory { id: 9 })
            .await
            .unwrap();
        let mut bytes = [0; 256];
        peer.readable().await.unwrap();
        let count = peer.try_read(&mut bytes).unwrap();
        assert!(matches!(
            serde_json::from_slice::<Request>(&bytes[..count]).unwrap(),
            Request::GetHistory { id: 9 }
        ));
    })
    .await;
    let elapsed = start.elapsed();
    release_tx.send(()).unwrap();
    hydration.await.unwrap();
    result.expect("quota disk reads must not delay bootstrap requests");
    eprintln!(
        "bootstrap while snapshot read blocked: {}us",
        elapsed.as_micros()
    );
}

#[test]
fn measure_local_quota_hydration_cost() {
    let socket = server::socket_path();
    let started = Instant::now();
    let imported = crate::usage::hydrate_remote_account_usage(&socket);
    eprintln!(
        "local quota hydration: {}us, imported={imported}",
        started.elapsed().as_micros()
    );
}

#[tokio::test]
async fn named_profile_rejects_resume_before_connecting() {
    let result = RemoteConnection::connect_with_session_and_profile(
        Some("existing-session"),
        None,
        false,
        None,
        false,
        None,
        Some("reviewer"),
    )
    .await;
    let error = match result {
        Ok(_) => panic!("resume with a creation-only profile must fail"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("--agent cannot be used"));
}

#[test]
fn cli_account_pins_require_host_bootstrap_instead_of_weak_subscribe_labels() {
    let _guard = crate::storage::lock_test_env();
    set_startup_account_pins(vec![("claude".to_string(), "claude-fox".to_string())]);
    assert!(take_startup_accounts().is_some());
    assert!(take_startup_accounts().is_none());
    let (pins, supports) = take_subscribe_account_fields();
    assert!(pins.is_empty());
    assert!(supports);
}

#[tokio::test]
async fn route_selection_wire_marks_only_automatic_failover() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    let selection = crate::provider::RouteSelection {
        model: "gpt-test".into(),
        runtime_key: jcode_provider_core::RuntimeKey::OpenAIOAuth,
        api_method: "openai-oauth@openai-fox".into(),
        provider_label: "OpenAI".into(),
        detail: String::new(),
    };
    remote.set_route_selection(selection.clone()).await.unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let manual: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(manual["type"], "set_route");
    assert!(manual.get("automatic_failover").is_none());
    remote
        .set_route_selection_for_failover(selection)
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    let automatic: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(automatic["type"], "set_route");
    assert_eq!(automatic["automatic_failover"], true);
}

#[tokio::test]
async fn detached_auth_changed_notification_does_not_wait_for_writer_lock() {
    let mut remote = RemoteConnection::dummy();
    let writer = remote.writer();
    let _guard = writer.lock().await;

    let start = Instant::now();
    remote.notify_auth_changed_detached();
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_millis(50),
        "detached notify_auth_changed should return immediately, took {:?}",
        elapsed
    );
    assert_eq!(remote.next_request_id, 2);
}

#[tokio::test]
async fn native_resume_filters_duplicate_control_done_but_preserves_turn_done() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, mut writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.resume_session("running-session").await.unwrap();
    let mut request = String::new();
    reader.read_line(&mut request).await.unwrap();
    let id = match serde_json::from_str::<Request>(&request).unwrap() {
        Request::ResumeSession { id, .. } => id,
        other => panic!("expected resume, got {other:?}"),
    };
    writer.write_all(format!(
        "{{\"type\":\"done\",\"id\":{id}}}\n{{\"type\":\"done\",\"id\":{id}}}\n{{\"type\":\"text_delta\",\"text\":\"Still working\"}}\n{{\"type\":\"done\",\"id\":44}}\n"
    ).as_bytes()).await.unwrap();
    assert!(matches!(remote.next_event().await,
        RemoteRead::Event(ServerEvent::TextDelta { text }) if text == "Still working"));
    assert!(matches!(
        remote.next_event().await,
        RemoteRead::Event(ServerEvent::Done { id: 44 })
    ));

    // An ordinary Message's Done still completes normally on this client.
    let message_id = remote.send_message("next turn".to_string()).await.unwrap();
    writer
        .write_all(format!("{{\"type\":\"done\",\"id\":{message_id}}}\n").as_bytes())
        .await
        .unwrap();
    assert!(matches!(remote.next_event().await,
        RemoteRead::Event(ServerEvent::Done { id }) if id == message_id));
}

#[tokio::test]
async fn explicit_resume_rearms_history_replay_without_appending_locally() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote
        ._dummy_peer
        .take()
        .expect("dummy remote should retain peer stream");
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.mark_history_loaded();

    remote
        .resume_session("session_orphaned_after_reload")
        .await
        .expect("resume request should send");

    assert!(
        !remote.has_loaded_history(),
        "target persisted History must not be mistaken for the source session's replay"
    );
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .expect("resume request should be readable by peer");
    assert!(matches!(
        serde_json::from_str::<Request>(&line).expect("resume request should deserialize"),
        Request::ResumeSession { session_id, .. }
            if session_id == "session_orphaned_after_reload"
    ));
}

#[tokio::test]
async fn detached_auth_changed_notification_sends_provider_hint() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote
        ._dummy_peer
        .take()
        .expect("dummy remote should retain peer stream");
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);

    remote.notify_auth_changed_for_provider_detached(Some("azure-openai"));

    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(1), reader.read_line(&mut line))
        .await
        .expect("auth changed request should be sent before timeout")
        .expect("auth changed request should be readable by peer");

    assert_eq!(remote.next_request_id, 2);
    assert!(matches!(
        serde_json::from_str::<Request>(&line).expect("auth changed request should deserialize"),
        Request::NotifyAuthChanged {
            id: 1,
            provider: Some(provider),
            auth: None,
            prefer_strongest: false,
        } if provider == "azure-openai"
    ));
}

#[path = "backend/tests/controls.rs"]
mod controls;
#[path = "backend/tests/frames.rs"]
mod frames;
