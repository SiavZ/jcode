// Purpose: Check cloud revocation ordering, polling, stalled writes, focus reports and capability-gated rewind.
// Invariants: Use paired streams to verify request IDs, state changes and the absence of duplicate traffic.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend/tests/controls.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend_cloud.rs
// ├── crates/jcode-tui/src/tui/backend_poll_policy.rs
// ├── crates/jcode-tui/src/tui/backend_protocol_io.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn runtime_command_writes_control_request_without_prompt() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    let args = vec!["set".to_string(), "model with spaces".to_string()];
    let id = remote
        .runtime_command("subagent_model", args.clone())
        .await
        .unwrap();
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(1), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let request: Request = serde_json::from_str(&line).unwrap();
    assert!(
        matches!(request, Request::RuntimeCommand { id: wire_id, command, args: wire_args }
        if wire_id == id && command == "subagent_model" && wire_args == args)
    );
    assert_eq!(remote.next_request_id_for_test(), id + 1);
    assert!(remote.control_done_ids.lock().unwrap().is_empty());
    line.clear();
    assert!(
        tokio::time::timeout(Duration::from_millis(10), reader.read_line(&mut line))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn cloud_session_switch_revokes_and_aborts_before_request() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.session_id = Some("old".into());
    let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
    remote.bind_cloud_authority(&live);
    let callback = tokio::spawn(std::future::pending::<()>());
    remote.track_cloud_callback(&callback);
    remote.resume_session("new").await.unwrap();
    assert!(!live.load(std::sync::atomic::Ordering::SeqCst));
    assert!(callback.await.unwrap_err().is_cancelled());
    for kind in ["configure_tools", "resume_session"] {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["type"], kind);
    }
}

#[tokio::test]
async fn cloud_clear_revokes_before_new_conversation() {
    let mut remote = RemoteConnection::dummy();
    let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
    remote.bind_cloud_authority(&live);
    remote.clear().await.unwrap();
    assert!(!live.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn cloud_configuration_is_written_before_message() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote
        .configure_cloud_tools(crate::protocol::SessionToolConfig::default())
        .await
        .unwrap();
    remote.send_message("continue".into()).await.unwrap();
    for kind in ["configure_tools", "message"] {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["type"], kind);
    }
}

#[tokio::test]
async fn cloud_expiry_revokes_without_midturn_protocol_write() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
    RemoteConnection::cloud_expiry_revoke(live.clone(), tokio::time::Instant::now())
        .await
        .unwrap();
    assert!(!live.load(std::sync::atomic::Ordering::SeqCst));
    let mut line = String::new();
    assert!(
        tokio::time::timeout(Duration::from_millis(10), reader.read_line(&mut line))
            .await
            .is_err()
    );
}

#[test]
fn account_usage_poll_is_immediate_then_throttled() {
    let now = Instant::now();
    let focused = account_usage_poll_interval(true);
    assert!(account_usage_poll_due(None, now, focused));
    assert!(!account_usage_poll_due(Some(now), now, focused));
    assert!(!account_usage_poll_due(
        Some(now),
        now + Duration::from_secs(29),
        focused
    ));
    assert!(account_usage_poll_due(
        Some(now),
        now + Duration::from_secs(30),
        focused
    ));
}

#[test]
fn account_usage_poll_is_slow_unfocused_and_catches_up_on_focus() {
    let now = Instant::now();
    let unfocused = account_usage_poll_interval(false);
    // A window that has never polled still gets its first snapshot.
    assert!(account_usage_poll_due(None, now, unfocused));
    let later = now + Duration::from_secs(120);
    assert!(!account_usage_poll_due(Some(now), later, unfocused));
    // The same elapsed time is overdue the moment the window is focused.
    assert!(account_usage_poll_due(
        Some(now),
        later,
        account_usage_poll_interval(true)
    ));
    assert!(account_usage_poll_due(
        Some(now),
        now + Duration::from_secs(300),
        unfocused
    ));
}

#[tokio::test]
async fn account_usage_poll_sends_once_and_filters_control_done() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.poll_account_usage().await.unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["type"], "account_usage");
    let id = request["id"].as_u64().unwrap();
    let next_id = remote.next_request_id;
    remote.poll_account_usage().await.unwrap();
    assert_eq!(remote.next_request_id, next_id);
    let mut stray = 0;
    let done = serde_json::to_vec(&ServerEvent::Done { id }).unwrap();
    assert!(matches!(
        remote.classify_protocol_line(done, &mut stray),
        LineOutcome::Skip
    ));
}

#[tokio::test]
async fn account_usage_poll_keeps_checking_an_unfocused_usage_limit_hold() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    remote.last_account_usage_poll = Some(Instant::now() - Duration::from_secs(60));
    remote
        .poll_account_usage_for_focus(false, true)
        .await
        .unwrap();
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(1), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["type"], "account_usage");
    assert_eq!(request["recovery"], true);
}

#[tokio::test]
async fn request_send_does_not_block_ui_when_server_stops_reading() {
    // Regression: the TUI awaited socket writes inline, so when the daemon's
    // receive buffer filled while it was blocked writing to us, the UI loop
    // stopped reading and both ends deadlocked (frozen session).
    let mut remote = RemoteConnection::dummy();
    let writer = remote.writer();
    let _guard = writer.lock().await;

    let result = tokio::time::timeout(Duration::from_secs(1), async {
        for _ in 0..64 {
            remote.request_todos().await.expect("queued");
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "request sends must not wait on the socket writer"
    );
}

#[tokio::test]
async fn focus_is_reported_once_per_change_and_only_to_servers_that_accept_it() {
    let mut remote = RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = BufReader::new(reader);

    // An older server never advertises the capability and would answer the
    // request with an error, so nothing may be sent to it.
    remote.sync_focus(false, false).await;
    remote.note_server_capabilities(&["session_tools".to_string()]);
    remote.sync_focus(false, false).await;
    // Stream keepalive Pongs carry no capabilities and must not unset support.
    remote.note_server_capabilities(&[crate::protocol::CLIENT_FOCUS_CAPABILITY.to_string()]);
    remote.note_server_capabilities(&[]);

    remote.sync_focus(false, false).await;
    remote.sync_focus(false, false).await;
    // Going out of sight is a change worth one report, and so is coming back.
    remote.sync_focus(false, true).await;
    remote.sync_focus(false, true).await;
    remote.sync_focus(false, false).await;
    remote.sync_focus(true, false).await;
    // A focused window is never reported hidden, whatever a stale probe says.
    remote.sync_focus(true, true).await;
    let marker = remote.request_todos().await.unwrap();

    let mut seen = Vec::new();
    loop {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
            .await
            .expect("request arrives")
            .unwrap();
        match serde_json::from_str::<Request>(&line).unwrap() {
            Request::ClientFocus {
                focused, hidden, ..
            } => seen.push((focused, hidden)),
            Request::GetTodos { id } if id == marker => break,
            other => panic!("unexpected request {other:?}"),
        }
    }
    assert_eq!(
        seen,
        vec![(false, false), (false, true), (false, false), (true, false)]
    );
}

#[tokio::test]
async fn rewind_wire_requires_capability_and_correlates_modes_without_resetting_files_history() {
    let mut remote = RemoteConnection::dummy();
    let mut reader = BufReader::new(remote.take_dummy_peer().unwrap());
    assert!(!remote.supports_rewind_checkpoints());
    assert!(remote.list_rewind_checkpoints().await.is_err());
    assert!(
        remote
            .rewind_checkpoint("stable".into(), crate::protocol::RewindMode::FilesOnly)
            .await
            .is_err()
    );
    let mut line = String::new();
    assert!(
        tokio::time::timeout(Duration::from_millis(20), reader.read_line(&mut line))
            .await
            .is_err()
    );
    remote.note_server_capabilities(&["rewind_checkpoints".into()]);
    remote.note_server_capabilities(&[]);
    assert!(remote.supports_rewind_checkpoints());
    let id = remote.list_rewind_checkpoints().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        serde_json::json!({"type":"list_rewind_checkpoints","id":id})
    );
    let mut previous = id;
    for mode in [
        crate::protocol::RewindMode::FilesOnly,
        crate::protocol::RewindMode::ConversationOnly,
        crate::protocol::RewindMode::ConversationAndFiles,
    ] {
        remote.mark_history_loaded();
        let next = remote
            .rewind_checkpoint("immutable-session-target".into(), mode)
            .await
            .unwrap();
        assert!(next > previous);
        previous = next;
        assert_eq!(remote.has_loaded_history(), !mode.restores_conversation());
        line.clear();
        tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap(),
            serde_json::json!({"type":"rewind_checkpoint","id":next,"checkpoint_id":"immutable-session-target","mode":mode})
        );
    }
}
