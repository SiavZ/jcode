// Purpose: Hold the agent during response-tool refresh and exercise prewarming and member readiness.
// Invariants: Skip busy prewarm, release the lock before pending preparation and preserve running startup status.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/readiness.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/subscription_readiness.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn user_response_capability_does_not_block_busy_attachment() {
    let _env = crate::storage::lock_test_env();
    let agent = Arc::new(Mutex::new(Agent::new(
        Arc::new(MockProvider),
        Registry::empty(),
    )));
    let busy = agent.lock().await;
    let session_id = busy.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let connections = Arc::new(RwLock::new(HashMap::from([(
        "desktop".into(),
        ClientConnectionInfo {
            client_id: "desktop".into(),
            session_id: session_id.clone(),
            client_instance_id: None,
            debug_client_id: None,
            connected_at: Instant::now(),
            last_seen: Instant::now(),
            is_processing: false,
            current_tool_name: None,
            terminal_env: Vec::new(),
            supports_user_response: true,
            ask_user_tx: None,
            disconnect_tx: mpsc::unbounded_channel().0,
        },
    )])));
    let registry = busy.registry();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        super::super::response_capability::refresh_session(&sessions, &connections, &session_id),
    )
    .await
    .expect("busy attachment must not wait for the running turn");
    assert!(
        !registry
            .tool_names()
            .await
            .iter()
            .any(|n| n == "user_response")
    );
    drop(busy);
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            if registry
                .tool_names()
                .await
                .iter()
                .any(|n| n == "user_response")
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("capability applied after the turn releases the lock");
    connections
        .write()
        .await
        .get_mut("desktop")
        .unwrap()
        .supports_user_response = false;
    super::super::response_capability::refresh_session(&sessions, &connections, &session_id).await;
    assert!(
        !registry
            .tool_names()
            .await
            .iter()
            .any(|n| n == "user_response")
    );
}

struct IdlePrewarmProvider(Arc<tokio::sync::Notify>, bool);

#[async_trait]
impl Provider for IdlePrewarmProvider {
    async fn prewarm(&self, _tools: &[ToolDefinition], _system: &str) {
        self.0.notify_one();
        if self.1 {
            std::future::pending::<()>().await;
        }
    }

    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        panic!("idle prewarm must not generate a response");
    }

    fn name(&self) -> &str {
        "idle-prewarm-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(Arc::clone(&self.0), self.1))
    }
}

#[tokio::test]
async fn idle_prewarm_starts_before_user_input_and_skips_busy_sessions() {
    let notification = Arc::new(tokio::sync::Notify::new());
    let provider: Arc<dyn Provider> =
        Arc::new(IdlePrewarmProvider(Arc::clone(&notification), false));
    let registry = Registry::new(Arc::clone(&provider)).await;
    let _env = crate::storage::lock_test_env();
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let busy = agent.lock().await;
    assert!(
        !prewarm_idle_agent(&agent),
        "reconnect must not wait for an active turn"
    );
    drop(busy);
    assert!(prewarm_idle_agent(&agent));
    tokio::time::timeout(std::time::Duration::from_secs(5), notification.notified())
        .await
        .expect("idle subscription should prewarm before any user message");
}

#[tokio::test]
async fn idle_prewarm_never_holds_agent_lock_across_pending_preparation() {
    let notification = Arc::new(tokio::sync::Notify::new());
    let provider: Arc<dyn Provider> =
        Arc::new(IdlePrewarmProvider(Arc::clone(&notification), true));
    let registry = Registry::new(Arc::clone(&provider)).await;
    let _env = crate::storage::lock_test_env();
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    assert!(!prewarm_idle_agent(&agent));
    assert!(
        agent.try_lock().is_ok(),
        "foreground must not wait for warmup"
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), notification.notified())
        .await
        .expect("pending provider hook was polled once and cancelled");
}

#[tokio::test]
async fn subscribe_does_not_mark_running_startup_worker_ready() {
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "worker".to_string(),
        test_swarm_member("worker", "running"),
    )])));
    assert!(!subscribe_should_mark_ready("worker", &swarm_members).await);
}

#[tokio::test]
async fn subscribe_marks_non_running_member_ready() {
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "worker".to_string(),
        test_swarm_member("worker", "spawned"),
    )])));
    assert!(subscribe_should_mark_ready("worker", &swarm_members).await);
}
