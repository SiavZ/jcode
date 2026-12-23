// Purpose: Host real socket clients backed by a pin-recording provider and exercise credential replacement.
// Invariants: Migrate only the sender, reject stale identities and keep independent provider forks.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/session_accounts_tests.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_accounts_tests/pinning.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: async_trait [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Per-session accounts over a real socket: two sessions on one server, a
//! fake provider that records `set_account_pin`, and the stored auth.json.

#![cfg_attr(test, allow(clippy::await_holding_lock))]
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{AccountPin, AccountProviderKind, EventStream, Provider};
use async_trait::async_trait;
use futures::stream;
use std::sync::Mutex as StdMutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// `set_account_pin` calls shared by every fork of the fake provider.
type PinCalls = Arc<StdMutex<Vec<(AccountProviderKind, Option<String>)>>>;

/// Provider fork that keeps its own pin (like the real runtimes) and records
/// every `set_account_pin` call in a log shared by all forks.
#[derive(Clone)]
struct PinRecordingProvider {
    pin: Arc<StdMutex<BTreeMap<AccountProviderKind, AccountPin>>>,
    calls: PinCalls,
    reports_pins: bool,
}

use std::collections::BTreeMap;

impl PinRecordingProvider {
    fn new() -> Self {
        Self {
            pin: Arc::new(StdMutex::new(BTreeMap::new())),
            calls: Arc::new(StdMutex::new(Vec::new())),
            reports_pins: true,
        }
    }
}

#[async_trait]
impl Provider for PinRecordingProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Ok(Box::pin(stream::iter(vec![
            Ok(StreamEvent::TextDelta("ok".into())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }
    fn name(&self) -> &str {
        "pin-recording"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            pin: Arc::new(StdMutex::new(self.pin.lock().unwrap().clone())),
            calls: Arc::clone(&self.calls),
            reports_pins: self.reports_pins,
        })
    }
    fn fork_for_new_session(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            pin: Arc::new(StdMutex::new(BTreeMap::new())),
            calls: Arc::clone(&self.calls),
            reports_pins: self.reports_pins,
        })
    }
    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        if !self.reports_pins {
            return None;
        }
        self.pin.lock().unwrap().get(&kind).cloned()
    }
    fn set_account_pin(&self, kind: AccountProviderKind, pin: Option<AccountPin>) -> Result<()> {
        if !self.reports_pins {
            return Ok(());
        }
        self.calls
            .lock()
            .unwrap()
            .push((kind, pin.as_ref().map(|pin| pin.label.clone())));
        let mut pins = self.pin.lock().unwrap();
        match pin {
            Some(pin) => {
                pins.insert(kind, pin);
            }
            None => {
                pins.remove(&kind);
            }
        }
        Ok(())
    }
}

fn claude_account(label: &str, email: &str) -> crate::auth::claude::AnthropicAccount {
    crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: format!("access-{label}"),
        refresh: format!("refresh-{label}"),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: Some(email.to_string()),
        subscription_type: Some("max".to_string()),
        scopes: Vec::new(),
    }
}

/// Three stored Claude accounts; otter (the first) is the default.
fn store_three_claude_accounts() {
    for (label, email) in [
        ("claude-otter", "otter@example.com"),
        ("claude-fox", "fox@example.com"),
        ("claude-panda", "panda@example.com"),
    ] {
        crate::auth::claude::upsert_account(claude_account(label, email)).expect("store account");
    }
    assert_eq!(stored_claude_default().as_deref(), Some("claude-otter"));
}

fn stored_claude_default() -> Option<String> {
    crate::auth::claude::load_auth_file()
        .expect("auth file")
        .active_anthropic_account
}

struct TestServer {
    sessions: SessionAgents,
    connect: Box<
        dyn Fn() -> (
            tokio::task::JoinHandle<Result<()>>,
            crate::transport::Stream,
        ),
    >,
}

fn test_server(provider_template: Arc<dyn Provider>) -> TestServer {
    let sessions: SessionAgents = Arc::new(crate::server::session_manager::SessionManager::new());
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
    let (debug_response_tx, _) = broadcast::channel(8);
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (global_event_tx, _) = broadcast::channel(8);
    let global_is_processing = Arc::new(RwLock::new(false));
    let shutdown_signals = Arc::new(RwLock::new(HashMap::new()));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let mcp_pool = Arc::new(crate::mcp::SharedMcpPool::from_default_config());
    let sessions_for_connect = Arc::clone(&sessions);
    let connect = move || {
        let (server_stream, client_stream) = crate::transport::Stream::pair().expect("socket pair");
        let task = tokio::spawn(handle_client(
            server_stream,
            Arc::clone(&sessions_for_connect),
            global_event_tx.clone(),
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
            debug_response_tx.clone(),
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
        (task, client_stream)
    };
    TestServer {
        sessions,
        connect: Box::new(connect),
    }
}

struct TestClient {
    reader: BufReader<crate::transport::ReadHalf>,
    writer: crate::transport::WriteHalf,
    events: Vec<ServerEvent>,
}

impl TestClient {
    fn new(stream: crate::transport::Stream) -> Self {
        let (reader, writer) = stream.into_split();
        Self {
            reader: BufReader::new(reader),
            writer,
            events: Vec::new(),
        }
    }

    async fn send(&mut self, value: serde_json::Value) {
        self.writer
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
    }

    /// Read until `predicate` matches. Every event read is kept in `events`.
    async fn until(&mut self, predicate: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let mut line = String::new();
                assert!(self.reader.read_line(&mut line).await.unwrap() > 0);
                let event: ServerEvent = serde_json::from_str(&line).unwrap();
                self.events.push(event.clone());
                if predicate(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("daemon event timeout; events so far: {:?}", self.events))
    }

    async fn subscribe(
        &mut self,
        id: u64,
        dir: &std::path::Path,
        supports_accounts: bool,
    ) -> String {
        self.send(serde_json::json!({
            "type": "subscribe",
            "id": id,
            "working_dir": dir,
            "supports_session_accounts": supports_accounts,
        }))
        .await;
        self.until(|e| matches!(e, ServerEvent::Done { id: done } if *done == id))
            .await;
        self.events
            .iter()
            .rev()
            .find_map(|event| match event {
                ServerEvent::SessionId { session_id } => Some(session_id.clone()),
                _ => None,
            })
            .expect("subscribe announces the session id")
    }
}

async fn session_pin(server: &TestServer, session_id: &str) -> Option<String> {
    let agent = server
        .sessions
        .read()
        .await
        .get(session_id)
        .cloned()
        .expect("live session");
    let guard = agent.lock().await;
    guard
        .provider_handle()
        .account_pin(AccountProviderKind::Claude)
        .map(|pin| pin.label)
}

#[tokio::test]
async fn replacement_request_migrates_only_the_sender_and_rejects_stale_identities() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let runtime = tempfile::TempDir::new().expect("runtime");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    store_three_claude_accounts();
    let server = test_server(Arc::new(PinRecordingProvider::new()));
    let (_t1, s1) = (server.connect)();
    let (_t2, s2) = (server.connect)();
    let mut c1 = TestClient::new(s1);
    let mut c2 = TestClient::new(s2);
    let id1 = c1.subscribe(10, sandbox.root(), true).await;
    let id2 = c2.subscribe(20, sandbox.root(), true).await;
    for client in [&mut c1, &mut c2] {
        client
            .send(serde_json::json!({
                "type": "set_session_account", "id": 30,
                "provider": "claude", "label": "claude-fox"
            }))
            .await;
        client
            .until(|e| matches!(e, ServerEvent::Done { id: 30 }))
            .await;
    }
    // Empty windows intentionally have no transcript on disk. Start a synthetic
    // conversation before asserting that a later identity migration is durable.
    c1.send(serde_json::json!({"type": "message", "id": 29, "content": "hello"}))
        .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 29 }))
        .await;
    let old = crate::auth::claude::pin_for_label("claude-fox").unwrap();
    crate::auth::claude::replace_account_if_unchanged(
        "claude-fox",
        old.identity.as_deref(),
        claude_account("claude-fox", "replacement@example.invalid"),
    )
    .expect("save verified synthetic replacement");
    let new = crate::auth::claude::pin_for_label("claude-fox").unwrap();

    // A stale replacement target and an unrelated old pin must both be no-ops.
    for (request_id, old_identity, new_identity) in [
        (31, "fox@example.com", "stale@example.invalid"),
        (32, "another@example.invalid", "replacement@example.invalid"),
    ] {
        c1.send(serde_json::json!({
            "type": "replace_session_account_identity", "id": request_id,
            "provider": "claude", "label": "claude-fox",
            "old_identity": old_identity, "new_identity": new_identity
        }))
        .await;
        c1.until(|e| matches!(e, ServerEvent::Done { id } if *id == request_id))
            .await;
        let agent = server.sessions.read().await.get(&id1).cloned().unwrap();
        assert_eq!(agent.lock().await.account_pins().get("claude"), Some(&old));
    }

    c1.send(serde_json::json!({
        "type": "replace_session_account_identity", "id": 33,
        "provider": "claude", "label": "claude-fox",
        "old_identity": old.identity, "new_identity": new.identity
    }))
    .await;
    c1.until(|e| matches!(e, ServerEvent::Done { id: 33 }))
        .await;
    for (session_id, expected) in [(&id1, &new), (&id2, &old)] {
        let agent = server
            .sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .unwrap();
        let guard = agent.lock().await;
        assert_eq!(guard.account_pins().get("claude"), Some(expected));
        assert_eq!(
            guard
                .provider_handle()
                .account_pin(AccountProviderKind::Claude)
                .as_ref(),
            Some(expected),
        );
    }
    assert_eq!(
        crate::session::Session::load(&id1)
            .unwrap()
            .account_pins
            .get("claude"),
        Some(&new),
        "the migrated identity must survive a daemon restart",
    );
    assert_eq!(stored_claude_default().as_deref(), Some("claude-otter"));
    assert_eq!(crate::auth::claude::list_accounts().unwrap().len(), 3);
    assert!(c1.events.iter().any(|event| matches!(
        event, ServerEvent::SessionAccountChanged { reason: Some(reason), .. }
            if reason.contains("replaced login")
    )));
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

#[path = "session_accounts_tests/pinning.rs"]
mod pinning;
