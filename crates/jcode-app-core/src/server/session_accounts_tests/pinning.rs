// Purpose: Compare explicit and legacy account requests, subscribed pins and persisted account history.
// Invariants: Preserve unrelated sessions and stored defaults and report unavailable accounts to the requesting client.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/session_accounts_tests/pinning.rs
// ├── crates/jcode-app-core/src/server/session_accounts_tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn set_session_account_does_not_change_other_sessions_or_default() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let provider = PinRecordingProvider::new();
    let server = test_server(Arc::new(provider.clone()));

    let (_t1, s1) = (server.connect)();
    let (_t2, s2) = (server.connect)();
    let mut c1 = TestClient::new(s1);
    let mut c2 = TestClient::new(s2);
    let id1 = c1.subscribe(10, sandbox.root(), true).await;
    let id2 = c2.subscribe(20, sandbox.root(), true).await;
    assert_ne!(id1, id2);

    c1.send(serde_json::json!({
        "type": "set_session_account", "id": 30, "provider": "claude", "label": "claude-fox"
    }))
    .await;
    let changed = c1
        .until(|e| matches!(e, ServerEvent::SessionAccountChanged { .. }))
        .await;
    assert!(matches!(
        &changed,
        ServerEvent::SessionAccountChanged { provider, label: Some(label), pinned: true, is_default: false, .. }
            if provider == "claude" && label == "claude-fox"
    ));
    c1.until(|e| matches!(e, ServerEvent::Done { id: 30 }))
        .await;

    assert_eq!(
        session_pin(&server, &id1).await.as_deref(),
        Some("claude-fox")
    );
    assert_eq!(
        session_pin(&server, &id2).await,
        None,
        "S2 must stay unpinned"
    );
    assert_eq!(
        stored_claude_default().as_deref(),
        Some("claude-otter"),
        "a per-window switch must not rewrite the stored default"
    );
    assert_eq!(crate::auth::claude::get_active_account_override(), None);
    assert_eq!(
        crate::auth::claude::active_account_label().as_deref(),
        Some("claude-otter")
    );
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        &[(AccountProviderKind::Claude, Some("claude-fox".to_string()))],
        "exactly one pin call, on S1's provider"
    );
    // The pin is persisted with an identity, so a later relabel cannot move
    // it. A session reaches disk with its first prompt.
    c1.send(serde_json::json!({"type": "message", "id": 32, "content": "hello"}))
        .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 32 }))
        .await;
    let saved = crate::session::Session::load(&id1).expect("S1 persisted");
    assert_eq!(
        saved.account_pins.get("claude"),
        Some(&crate::auth::claude::pin_for_label("claude-fox").unwrap())
    );

    // Unpin S1: it follows the default again.
    c1.send(serde_json::json!({"type": "set_session_account", "id": 31, "provider": "claude"}))
        .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 31 }))
        .await;
    assert_eq!(session_pin(&server, &id1).await, None);
    assert!(
        crate::session::Session::load(&id1)
            .expect("S1 persisted")
            .account_pins
            .is_empty()
    );
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

#[tokio::test]
async fn legacy_switch_request_pins_sender_only_and_keeps_default() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let provider = PinRecordingProvider::new();
    let server = test_server(Arc::new(provider.clone()));

    // An old client: no session-accounts capability.
    let (_t1, s1) = (server.connect)();
    let (_t2, s2) = (server.connect)();
    let mut c1 = TestClient::new(s1);
    let mut c2 = TestClient::new(s2);
    let id1 = c1.subscribe(10, sandbox.root(), false).await;
    let id2 = c2.subscribe(20, sandbox.root(), false).await;

    c1.send(serde_json::json!({
        "type": "switch_anthropic_account", "id": 40, "label": "claude-panda"
    }))
    .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 40 }))
        .await;
    assert!(
        !c1.events
            .iter()
            .any(|e| matches!(e, ServerEvent::Error { .. })),
        "legacy switch failed: {:?}",
        c1.events
    );
    assert!(
        !c1.events
            .iter()
            .any(|e| matches!(e, ServerEvent::SessionAccountChanged { .. })),
        "an old client must not receive session_account_changed"
    );

    assert_eq!(
        session_pin(&server, &id1).await.as_deref(),
        Some("claude-panda")
    );
    assert_eq!(
        session_pin(&server, &id2).await,
        None,
        "other session stays on the default"
    );
    let auth = crate::auth::claude::load_auth_file().expect("auth");
    assert_eq!(
        auth.active_anthropic_account.as_deref(),
        Some("claude-otter"),
        "auth.json active_anthropic_account must be unchanged"
    );
    assert_eq!(crate::auth::claude::get_active_account_override(), None);

    // `set_default_account` is the only request that moves the default, and
    // it does not repin anyone.
    c2.send(serde_json::json!({
        "type": "set_default_account", "id": 50, "provider": "claude", "label": "claude-fox"
    }))
    .await;
    c2.until(|e| matches!(e, ServerEvent::Done { id: 50 }))
        .await;
    assert_eq!(stored_claude_default().as_deref(), Some("claude-fox"));
    assert_eq!(crate::auth::claude::get_active_account_override(), None);
    assert_eq!(
        session_pin(&server, &id1).await.as_deref(),
        Some("claude-panda")
    );
    assert_eq!(session_pin(&server, &id2).await, None);
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

#[tokio::test]
async fn subscribe_account_pins_pin_the_new_session_and_history_reports_it() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let server = test_server(Arc::new(PinRecordingProvider::new()));

    let (_t1, s1) = (server.connect)();
    let mut c1 = TestClient::new(s1);
    c1.send(serde_json::json!({
        "type": "subscribe", "id": 10, "working_dir": sandbox.root(),
        "supports_session_accounts": true,
        "account_pins": [["claude", "claude-fox"]],
    }))
    .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 10 }))
        .await;
    c1.send(serde_json::json!({"type": "get_history", "id": 11}))
        .await;
    let ServerEvent::History {
        session_id,
        account_labels,
        ..
    } = c1
        .until(|e| matches!(e, ServerEvent::History { id: 11, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(
        session_pin(&server, &session_id).await.as_deref(),
        Some("claude-fox")
    );
    assert_eq!(
        account_labels,
        vec![crate::protocol::SessionAccountInfo {
            provider: "claude".to_string(),
            label: Some("claude-fox".to_string()),
            pinned: true,
            is_default: false,
            home: None,
        }]
    );
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

#[tokio::test]
async fn direct_runtime_persisted_pin_is_reported_in_account_event_catalog_and_history() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let mut provider = PinRecordingProvider::new();
    // Direct compatible runtimes inherit the trait's no-op setter and cannot
    // report a native OAuth account. Their session still persists its choice.
    provider.reports_pins = false;
    let server = test_server(Arc::new(provider));
    let (_task, stream) = (server.connect)();
    let mut client = TestClient::new(stream);
    let session_id = client.subscribe(10, sandbox.root(), true).await;
    client
        .send(serde_json::json!({
            "type": "set_session_account", "id": 20,
            "provider": "claude", "label": "claude-fox",
        }))
        .await;
    let changed = client
        .until(|event| matches!(event, ServerEvent::SessionAccountChanged { .. }))
        .await;
    assert!(matches!(changed, ServerEvent::SessionAccountChanged {
        label: Some(label), pinned: true, is_default: false, ..
    } if label == "claude-fox"));
    client
        .until(|event| matches!(event, ServerEvent::Done { id: 20 }))
        .await;
    let agent = server
        .sessions
        .read()
        .await
        .get(&session_id)
        .cloned()
        .unwrap();
    assert_eq!(
        agent.lock().await.account_pins()["claude"].label,
        "claude-fox"
    );
    assert_eq!(
        session_pin(&server, &session_id).await,
        None,
        "the direct runtime cannot report the session's persisted pin"
    );
    for (request, id) in [("get_model_catalog", 21), ("get_history", 22)] {
        client
            .send(serde_json::json!({"type": request, "id": id}))
            .await;
        let event = client.until(|event| matches!(event, ServerEvent::History { id: response, .. } if *response == id)).await;
        let ServerEvent::History { account_labels, .. } = event else {
            unreachable!()
        };
        assert_eq!(
            account_labels,
            vec![crate::protocol::SessionAccountInfo {
                provider: "claude".to_string(),
                label: Some("claude-fox".to_string()),
                pinned: true,
                is_default: false,
                home: None,
            }]
        );
    }
    client
        .send(serde_json::json!({"type": "set_session_account", "id": 23, "provider": "claude"}))
        .await;
    let changed = client
        .until(|event| matches!(event, ServerEvent::SessionAccountChanged { .. }))
        .await;
    assert!(matches!(changed, ServerEvent::SessionAccountChanged {
        label: Some(label), pinned: false, is_default: true, ..
    } if label == "claude-otter"));
    client
        .until(|event| matches!(event, ServerEvent::Done { id: 23 }))
        .await;
    assert!(agent.lock().await.account_pins().is_empty());
    assert_eq!(session_pin(&server, &session_id).await, None);
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

/// `--account` naming no account on the server: attaching still works, the
/// window keeps its account, and the client is told why.
#[tokio::test]
async fn subscribe_account_pin_not_found_is_reported_to_client() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let server = test_server(Arc::new(PinRecordingProvider::new()));

    let (_t1, s1) = (server.connect)();
    let mut c1 = TestClient::new(s1);
    c1.send(serde_json::json!({
        "type": "subscribe", "id": 10, "working_dir": sandbox.root(),
        "supports_session_accounts": true,
        "account_pins": [["claude", "claude-zebra"]],
    }))
    .await;
    let ServerEvent::SessionAccountChanged { reason, label, .. } = c1
        .until(|e| matches!(e, ServerEvent::SessionAccountChanged { .. }))
        .await
    else {
        unreachable!()
    };
    let reason = reason.expect("reason");
    assert!(
        reason.contains("claude-zebra")
            && reason.contains("not found")
            && reason.contains("claude-otter"),
        "{reason}"
    );
    assert_eq!(label.as_deref(), Some("claude-otter"));
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}
