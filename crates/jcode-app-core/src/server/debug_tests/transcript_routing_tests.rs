// Purpose: Verify transcript target and client debug sender resolution across connected, focused and live TUI sessions.
// Invariants: A requested session needs a connected TUI, the last-focused live session wins, and fallback picks the most recent live connection.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_tests/transcript_routing_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::super::{
    ClientConnectionInfo, ClientDebugState, resolve_client_debug_sender,
    resolve_transcript_target_session,
};
use crate::protocol::ServerEvent;
use crate::server::SwarmMember;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};

fn live_member(session_id: &str, connection_id: &str) -> SwarmMember {
    let (event_tx, _event_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let now = Instant::now();
    SwarmMember {
        session_id: session_id.to_string(),
        event_tx: event_tx.clone(),
        event_txs: HashMap::from([(connection_id.to_string(), event_tx)]),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: false,
        status: "ready".to_string(),
        detail: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".to_string(),
        joined_at: now,
        last_status_change: now,
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }
}

fn connection(session_id: &str, debug_client_id: &str, last_seen: Instant) -> ClientConnectionInfo {
    ClientConnectionInfo {
        client_id: format!("conn-{session_id}"),
        session_id: session_id.to_string(),
        client_instance_id: None,
        debug_client_id: Some(debug_client_id.to_string()),
        connected_at: last_seen,
        last_seen,
        is_processing: false,
        current_tool_name: None,
        terminal_env: Vec::new(),
        supports_user_response: false,
        ask_user_tx: None,
        disconnect_tx: mpsc::unbounded_channel().0,
    }
}

#[tokio::test]
async fn resolve_transcript_target_session_uses_requested_connected_session() {
    let client_connections = Arc::new(RwLock::new(HashMap::from([(
        "conn-1".to_string(),
        connection("session_abc", "debug-1", Instant::now()),
    )])));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "session_abc".to_string(),
        live_member("session_abc", "conn-1"),
    )])));

    let resolved = resolve_transcript_target_session(
        Some("session_abc".to_string()),
        &client_connections,
        &client_debug_state,
        &swarm_members,
    )
    .await
    .expect("resolve connected requested session");

    assert_eq!(resolved, "session_abc");
}

#[tokio::test]
async fn resolve_transcript_target_session_prefers_last_focused_live_session() {
    let _guard = crate::storage::lock_test_env();
    let jcode_dir = crate::storage::jcode_dir().expect("jcode dir");
    let active_dir = jcode_dir.join("active_pids");
    std::fs::create_dir_all(&active_dir).expect("create active_pids");
    std::fs::write(active_dir.join("session_focus"), "12345").expect("write active pid");
    crate::client_focus::remember_last_focused_session("session_focus")
        .expect("remember last focused session");

    let client_connections = Arc::new(RwLock::new(HashMap::from([(
        "conn-1".to_string(),
        connection("session_focus", "debug-1", Instant::now()),
    )])));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "session_focus".to_string(),
        live_member("session_focus", "conn-1"),
    )])));

    let resolved = resolve_transcript_target_session(
        None,
        &client_connections,
        &client_debug_state,
        &swarm_members,
    )
    .await
    .expect("resolve last-focused session");

    assert_eq!(resolved, "session_focus");
}

#[tokio::test]
async fn resolve_transcript_target_session_rejects_requested_session_without_connected_tui() {
    let client_connections = Arc::new(RwLock::new(HashMap::from([(
        "conn-1".to_string(),
        connection("session_abc", "debug-1", Instant::now()),
    )])));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));

    let err = resolve_transcript_target_session(
        Some("session_abc".to_string()),
        &client_connections,
        &client_debug_state,
        &swarm_members,
    )
    .await
    .expect_err("requested session without connected tui should error");

    assert!(
        err.to_string()
            .contains("does not have a connected TUI client")
    );
}

#[tokio::test]
async fn resolve_transcript_target_session_falls_back_to_most_recent_live_tui_when_last_focused_not_connected()
 {
    let _guard = crate::storage::lock_test_env();
    let jcode_dir = crate::storage::jcode_dir().expect("jcode dir");
    let active_dir = jcode_dir.join("active_pids");
    std::fs::create_dir_all(&active_dir).expect("create active_pids");
    std::fs::write(active_dir.join("session_stale"), "12345").expect("write active pid");
    crate::client_focus::remember_last_focused_session("session_stale")
        .expect("remember last focused session");

    let now = Instant::now();
    let client_connections = Arc::new(RwLock::new(HashMap::from([
        (
            "conn-1".to_string(),
            connection(
                "session_stale_debug",
                "debug-1",
                now - std::time::Duration::from_secs(60),
            ),
        ),
        (
            "conn-2".to_string(),
            connection("session_recent", "debug-2", now),
        ),
    ])));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState {
        active_id: Some("debug-1".to_string()),
        clients: HashMap::new(),
    }));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "session_recent".to_string(),
        live_member("session_recent", "conn-2"),
    )])));

    let resolved = resolve_transcript_target_session(
        None,
        &client_connections,
        &client_debug_state,
        &swarm_members,
    )
    .await
    .expect("resolve fallback live session");

    assert_eq!(resolved, "session_recent");
}

#[tokio::test]
async fn resolve_transcript_target_session_ignores_non_live_requesting_clients() {
    let now = Instant::now();
    let client_connections = Arc::new(RwLock::new(HashMap::from([
        (
            "conn-cli".to_string(),
            connection("session_cli", "debug-cli", now),
        ),
        (
            "conn-tui".to_string(),
            connection(
                "session_tui",
                "debug-tui",
                now - std::time::Duration::from_secs(30),
            ),
        ),
    ])));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState {
        active_id: Some("debug-cli".to_string()),
        clients: HashMap::new(),
    }));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "session_tui".to_string(),
        live_member("session_tui", "conn-tui"),
    )])));

    let resolved = resolve_transcript_target_session(
        None,
        &client_connections,
        &client_debug_state,
        &swarm_members,
    )
    .await
    .expect("resolve live tui session");

    assert_eq!(resolved, "session_tui");
}

#[tokio::test]
async fn resolve_client_debug_sender_uses_requested_session() {
    let (tx_target, _rx_target) = mpsc::unbounded_channel();
    let (tx_other, _rx_other) = mpsc::unbounded_channel();

    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    {
        let mut state = client_debug_state.write().await;
        state.register("debug-target".to_string(), tx_target.clone());
        state.register("debug-other".to_string(), tx_other.clone());
        state.active_id = Some("debug-other".to_string());
    }

    let now = Instant::now();
    let client_connections = Arc::new(RwLock::new(HashMap::from([
        (
            "target".to_string(),
            connection("session-target", "debug-target", now),
        ),
        (
            "other".to_string(),
            connection("session-other", "debug-other", now),
        ),
    ])));

    let (client_id, _sender) = resolve_client_debug_sender(
        Some("session-target"),
        &client_connections,
        &client_debug_state,
    )
    .await
    .expect("requested session should resolve");

    assert_eq!(client_id, "debug-target");
}

#[tokio::test]
async fn resolve_client_debug_sender_prefers_most_recent_requested_session_connection() {
    let (tx_old, _rx_old) = mpsc::unbounded_channel();
    let (tx_new, _rx_new) = mpsc::unbounded_channel();

    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    {
        let mut state = client_debug_state.write().await;
        state.register("debug-old".to_string(), tx_old.clone());
        state.register("debug-new".to_string(), tx_new.clone());
    }

    let now = Instant::now();
    let client_connections = Arc::new(RwLock::new(HashMap::from([
        (
            "old".to_string(),
            connection(
                "session-target",
                "debug-old",
                now - std::time::Duration::from_secs(30),
            ),
        ),
        (
            "new".to_string(),
            connection("session-target", "debug-new", now),
        ),
    ])));

    let (client_id, _sender) = resolve_client_debug_sender(
        Some("session-target"),
        &client_connections,
        &client_debug_state,
    )
    .await
    .expect("most recent session client should resolve");

    assert_eq!(client_id, "debug-new");
}

#[tokio::test]
async fn resolve_client_debug_sender_without_request_uses_active_client() {
    let (tx_a, _rx_a) = mpsc::unbounded_channel();
    let (tx_b, _rx_b) = mpsc::unbounded_channel();

    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    {
        let mut state = client_debug_state.write().await;
        state.register("debug-a".to_string(), tx_a.clone());
        state.register("debug-b".to_string(), tx_b.clone());
    }

    let client_connections = Arc::new(RwLock::new(HashMap::new()));

    let (client_id, _sender) =
        resolve_client_debug_sender(None, &client_connections, &client_debug_state)
            .await
            .expect("active client should resolve");

    assert_eq!(client_id, "debug-b");
}
