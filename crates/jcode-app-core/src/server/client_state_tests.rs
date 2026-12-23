// Purpose: Exercise early todo delivery, busy unsaved history and active tool lookup with shared provider fixtures.
// Invariants: Report the target session's busy tool first and allow todo delivery before backpressured history.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/account_pins.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_delta.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/hosted_identity.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/model_catalog.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/account_pins.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_delta.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/model_catalog.rs
// └── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
use super::{handle_get_history, handle_get_model_catalog, session_activity_snapshot};
use crate::agent::Agent;
use crate::message::{Message, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::server::ClientConnectionInfo;
use crate::tool::Registry;
use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashMap;
use std::io::BufRead as _;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::{Mutex, RwLock, mpsc};

struct MockProvider(Option<&'static str>);

#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn resume_todos_arrive_before_backpressured_large_history() {
    let _env = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());
    let session_id = "session_early_todo_backpressure";
    let item: crate::todo::TodoItem = serde_json::from_value(serde_json::json!({
        "id": "resume", "content": "Authoritative remote plan", "status": "in_progress", "priority": "high"
    })).unwrap();
    crate::todo::save_todos(session_id, &[item]).unwrap();
    let (stream, peer) = crate::transport::stream_pair().unwrap();
    let (_, write) = stream.into_split();
    let writer = Arc::new(Mutex::new(write));
    let started = Instant::now();
    let transfer = tokio::spawn(async move {
        super::send_resume_todos(session_id, &writer).await.unwrap();
        // An unread transcript cannot fit in the socket, reproducing the
        // original head-of-line blocking without any model or cloud traffic.
        tokio::io::AsyncWriteExt::write_all(&mut *writer.lock().await, &vec![b'x'; 14_000_000])
            .await
    });
    let mut reader = tokio::io::BufReader::new(peer);
    let mut line = String::new();
    tokio::time::timeout(
        Duration::from_secs(1),
        tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line),
    )
    .await
    .expect("todos must not wait for history transfer")
    .unwrap();
    let elapsed = started.elapsed();
    let event: crate::protocol::ServerEvent = serde_json::from_str(&line).unwrap();
    assert!(
        matches!(event, crate::protocol::ServerEvent::Todos { session_id: id, payload, .. }
        if id == session_id && payload.contains("Authoritative remote plan"))
    );
    assert!(
        !transfer.is_finished(),
        "large transcript should still be blocked while todos are usable"
    );
    eprintln!("authoritative todo arrival with 14 MB History blocked: {elapsed:?}");
    transfer.abort();
    let _ = transfer.await;
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(
            "mock provider complete should not be called in client_state tests"
        ))
    }

    fn name(&self) -> &str {
        "mock"
    }

    /// Deliberately different from `name()`: the provider class id and the
    /// profile label must not be interchangeable, or a fallback that reaches
    /// for `name()` where a display label belongs goes unnoticed (#1286).
    fn display_name(&self) -> String {
        "Mock Profile".to_string()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(self.0))
    }

    fn model(&self) -> String {
        "mock-model".to_string()
    }

    fn available_service_tiers(&self) -> Vec<&'static str> {
        if self.0.is_some() {
            vec!["priority", "flex"]
        } else {
            Vec::new()
        }
    }

    fn service_tier(&self) -> Option<String> {
        self.0.map(str::to_string)
    }

    fn reasoning_effort(&self) -> Option<String> {
        Some("high".to_string())
    }

    fn oauth_account_label(&self) -> Option<String> {
        self.0.map(|_| "daemon-work".to_string())
    }
}

#[tokio::test]
async fn session_activity_snapshot_prefers_live_tool_name_for_target_session() {
    let now = Instant::now();
    let client_connections = Arc::new(RwLock::new(HashMap::from([
        (
            "conn-idle".to_string(),
            ClientConnectionInfo {
                client_id: "conn-idle".to_string(),
                session_id: "other-session".to_string(),
                client_instance_id: None,
                debug_client_id: None,
                connected_at: now,
                last_seen: now,
                is_processing: true,
                current_tool_name: Some("bash".to_string()),
                terminal_env: Vec::new(),
                supports_user_response: false,
                ask_user_tx: None,
                disconnect_tx: mpsc::unbounded_channel().0,
            },
        ),
        (
            "conn-target".to_string(),
            ClientConnectionInfo {
                client_id: "conn-target".to_string(),
                session_id: "target-session".to_string(),
                client_instance_id: None,
                debug_client_id: None,
                connected_at: now,
                last_seen: now,
                is_processing: true,
                current_tool_name: Some("batch".to_string()),
                terminal_env: Vec::new(),
                supports_user_response: false,
                ask_user_tx: None,
                disconnect_tx: mpsc::unbounded_channel().0,
            },
        ),
    ])));

    let snapshot = session_activity_snapshot(&client_connections, "target-session", false)
        .await
        .expect("activity snapshot");

    assert!(snapshot.is_processing);
    assert_eq!(snapshot.current_tool_name.as_deref(), Some("batch"));
}

#[tokio::test]
async fn session_activity_snapshot_uses_fallback_when_no_live_connection_is_marked_busy() {
    let client_connections = Arc::new(RwLock::new(HashMap::<String, ClientConnectionInfo>::new()));

    let snapshot = session_activity_snapshot(&client_connections, "target-session", true)
        .await
        .expect("fallback snapshot");

    assert!(snapshot.is_processing);
    assert_eq!(snapshot.current_tool_name, None);
}

struct ReloadHistoryEnvGuard {
    prev_home: Option<std::ffi::OsString>,
    prev_runtime: Option<std::ffi::OsString>,
}

impl ReloadHistoryEnvGuard {
    fn new(home: &std::path::Path, runtime: &std::path::Path) -> Self {
        let prev_home = jcode_env::var_os("JCODE_HOME");
        let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
        crate::env::set_var("JCODE_HOME", home);
        crate::env::set_var("JCODE_RUNTIME_DIR", runtime);
        Self {
            prev_home,
            prev_runtime,
        }
    }
}

impl Drop for ReloadHistoryEnvGuard {
    fn drop(&mut self) {
        crate::server::clear_reload_marker();
        if let Some(prev_home) = self.prev_home.take() {
            crate::env::set_var("JCODE_HOME", prev_home);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
        if let Some(prev_runtime) = self.prev_runtime.take() {
            crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
    }
}

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "test serializes storage environment and deliberately holds the busy agent"
)]
async fn handle_get_history_busy_fresh_session_returns_empty_without_waiting() {
    let _env_guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let session_id = "session_fresh_busy_history";
    let mut session = crate::session::Session::create_with_id(session_id.into(), None, None);
    session.is_debug = false; // Ordinary empty panel under isolated test mode.
    let provider: Arc<dyn Provider> = Arc::new(MockProvider(Some("priority")));
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider.clone(),
        Registry::empty(),
        session,
        None,
    )));
    let snapshot_path = crate::session::session_path(session_id).unwrap();
    assert!(
        !snapshot_path.exists(),
        "fresh empty sessions are not persisted"
    );
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.to_string(), agent.clone())]),
    ));
    let connections = Arc::new(RwLock::new(HashMap::new()));
    let count = Arc::new(RwLock::new(1));
    let (stream, mut peer) = crate::transport::stream_pair().unwrap();
    let (_reader, write_half) = stream.into_split();
    let writer = Arc::new(Mutex::new(write_half));
    let busy_guard = agent.lock().await;

    // Keep the mutex held throughout, representing either idle prefetch or a
    // real turn. Concurrent requests must not queue behind either lock owner.
    let request = |id, processing| {
        handle_get_history(
            id,
            session_id,
            processing,
            &agent,
            &provider,
            &sessions,
            &connections,
            &count,
            &writer,
            "test-server",
            "test",
            None,
            false,
            false,
            None,
        )
    };
    for processing in [false, true] {
        let results = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            tokio::join!(
                request(1, processing),
                request(2, processing),
                request(3, processing)
            )
        })
        .await
        .expect("fresh history must not wait for busy agent");
        results.0.unwrap();
        results.1.unwrap();
        results.2.unwrap();
    }
    assert!(
        !snapshot_path.exists(),
        "fallback must not persist synthetic state"
    );

    // A nonexistent session is not the same as a registered, unsaved one.
    sessions.clear_for_test().await;
    assert!(request(4, false).await.is_err());
    // Publication captures the runtime observer from an idle Agent. Preserve
    // that invariant, then hold the Agent busy again for the corruption check.
    drop(busy_guard);
    sessions
        .register_new(session_id.into(), agent.clone())
        .await
        .unwrap();
    let busy_guard = agent.lock().await;
    // Corrupt snapshots must not silently become empty history either.
    std::fs::create_dir_all(snapshot_path.parent().unwrap()).unwrap();
    std::fs::write(&snapshot_path, b"not valid session json").unwrap();
    assert!(request(5, false).await.is_err());

    drop(busy_guard);
    drop(writer);
    let mut bytes = Vec::new();
    peer.read_to_end(&mut bytes).await.unwrap();
    let events: Vec<crate::protocol::ServerEvent> = std::io::Cursor::new(bytes)
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect();
    assert_eq!(events.len(), 6);
    for (index, event) in events.into_iter().enumerate() {
        match event {
            crate::protocol::ServerEvent::History {
                session_id: returned_id,
                messages,
                images,
                provider_name,
                provider_model,
                provider_oauth_account_label,
                reasoning_effort,
                service_tier,
                available_service_tiers,
                activity,
                all_sessions,
                client_count,
                ..
            } => {
                assert_eq!(returned_id, session_id);
                assert!(messages.is_empty());
                assert!(images.is_empty());
                assert_eq!(provider_name.as_deref(), Some("Mock Profile"));
                assert_eq!(provider_model.as_deref(), Some("mock-model"));
                assert_eq!(provider_oauth_account_label.as_deref(), Some("daemon-work"));
                assert_eq!(reasoning_effort.as_deref(), Some("high"));
                assert_eq!(service_tier.as_deref(), Some("priority"));
                assert_eq!(
                    available_service_tiers,
                    Some(vec!["priority".to_string(), "flex".to_string()])
                );
                assert_eq!(
                    activity.is_some_and(|activity| activity.is_processing),
                    index >= 3
                );
                assert_eq!(all_sessions, vec![session_id.to_string()]);
                assert_eq!(client_count, Some(1));
            }
            other => panic!("expected history, got {other:?}"),
        }
    }
    if let Some(home) = prev_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[path = "client_state_tests/model_catalog.rs"]
mod model_catalog;

#[path = "client_state_tests/hosted_identity.rs"]
mod hosted_identity;

#[path = "client_state_tests/account_pins.rs"]
mod account_pins;
#[path = "client_state_tests/discovery.rs"]
mod discovery;
#[path = "client_state_tests/history_delta.rs"]
mod history_delta;
#[path = "client_state_tests/history_snapshot.rs"]
mod history_snapshot;
#[path = "client_state_tests/recovery.rs"]
mod recovery;
