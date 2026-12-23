// Purpose: Exercise deferred context caps, model switches and reasoning changes with an occupied agent lock.
// Invariants: Reject stale session targets and verify persisted settings and sibling model changes after the lock is released.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_busy_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests/failover.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests/service_tier.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/provider_control_busy_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests/failover.rs
// └── crates/jcode-app-core/src/server/provider_control_busy_tests/service_tier.rs
#![allow(clippy::await_holding_lock)]
use super::*;
use crate::message::{Message, ToolDefinition};
use crate::provider::EventStream;
use async_trait::async_trait;
use std::sync::Mutex as StdMutex;
use tokio::time::{Duration, timeout};

struct IsolatedRuntimeDir {
    _prev_runtime: Option<std::ffi::OsString>,
    _temp: tempfile::TempDir,
}

impl IsolatedRuntimeDir {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("runtime dir");
        let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
        crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());
        Self {
            _prev_runtime: prev_runtime,
            _temp: temp,
        }
    }
}

impl Drop for IsolatedRuntimeDir {
    fn drop(&mut self) {
        if let Some(prev_runtime) = self._prev_runtime.take() {
            crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
    }
}

#[derive(Default)]
struct TestEffortProvider {
    model: StdMutex<Option<String>>,
    effort: StdMutex<Option<String>>,
    service_tier: StdMutex<Option<String>>,
    transport: StdMutex<Option<String>>,
}

#[async_trait]
impl Provider for TestEffortProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        panic!("complete should not run in provider control test")
    }

    fn name(&self) -> &str {
        "test-effort"
    }

    fn model(&self) -> String {
        self.model
            .lock()
            .expect("model lock")
            .clone()
            .unwrap_or_else(|| "test-model-a".to_string())
    }

    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        *self.model.lock().expect("model lock") = Some(model.to_string());
        Ok(())
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        vec!["test-model-a".to_string(), "test-model-b".to_string()]
    }

    fn context_window(&self) -> usize {
        if self.model() == "test-model-b" {
            32_000
        } else {
            16_000
        }
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.effort.lock().expect("effort lock").clone()
    }

    fn set_reasoning_effort(&self, effort: &str) -> anyhow::Result<()> {
        *self.effort.lock().expect("effort lock") = Some(effort.to_string());
        Ok(())
    }

    fn service_tier(&self) -> Option<String> {
        self.service_tier.lock().expect("service lock").clone()
    }

    fn set_service_tier(&self, service_tier: &str) -> anyhow::Result<()> {
        *self.service_tier.lock().expect("service lock") = Some(service_tier.to_string());
        Ok(())
    }

    fn transport(&self) -> Option<String> {
        self.transport.lock().expect("transport lock").clone()
    }

    fn set_transport(&self, transport: &str) -> anyhow::Result<()> {
        *self.transport.lock().expect("transport lock") = Some(transport.to_string());
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            model: StdMutex::new(Some(self.model())),
            effort: StdMutex::new(self.reasoning_effort()),
            service_tier: StdMutex::new(self.service_tier()),
            transport: StdMutex::new(self.transport()),
        })
    }
}

async fn test_agent(
    session_id: &str,
) -> (
    Arc<TestEffortProvider>,
    Arc<Mutex<Agent>>,
    mpsc::UnboundedSender<ServerEvent>,
    mpsc::UnboundedReceiver<ServerEvent>,
) {
    let provider = Arc::new(TestEffortProvider::default());
    let provider_dyn: Arc<dyn Provider> = provider.clone();
    let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
    let mut session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    session.model = Some(provider.model());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        Arc::clone(&provider_dyn),
        registry,
        session,
        None,
    )));
    let (client_event_tx, client_event_rx) = mpsc::unbounded_channel();
    (provider, agent, client_event_tx, client_event_rx)
}

#[tokio::test]
async fn set_context_cap_is_deferred_isolated_and_persisted() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let (_, agent, tx, mut rx) = test_agent("session_context_cap_control").await;
    let (_, other, _, _) = test_agent("session_context_cap_other").await;
    let original_other_budget = other.lock().await.effective_context_budget().await;
    handle_set_context_cap(70, "replaced-session".to_string(), Some(1), &agent, &tx).await;
    let rejected = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(rejected, ServerEvent::Error { id: 70, .. }));
    assert_eq!(
        agent.lock().await.effective_context_budget().await,
        original_other_budget
    );
    let lock = agent.lock().await;
    timeout(
        Duration::from_millis(100),
        handle_set_context_cap(
            71,
            "session_context_cap_control".to_string(),
            Some(8_000),
            &agent,
            &tx,
        ),
    )
    .await
    .unwrap();
    assert!(rx.try_recv().is_err());
    drop(lock);
    let event = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        event,
        ServerEvent::ContextCapChanged {
            id: 71,
            max_context_tokens: Some(8_000),
            effective_budget: 8_000,
            ..
        }
    ));
    assert_eq!(
        other.lock().await.effective_context_budget().await,
        original_other_budget
    );
    let saved = crate::session::Session::load("session_context_cap_control").unwrap();
    assert_eq!(saved.context_cap, Some(8_000));
    let provider: Arc<dyn Provider> = Arc::new(TestEffortProvider::default());
    let registry = crate::tool::Registry::new(Arc::clone(&provider)).await;
    let mut resumed = Agent::new_with_session(provider, registry, saved, None);
    assert_eq!(resumed.effective_context_budget().await, 8_000);
    assert_eq!(
        resumed.set_context_cap(Some(100_000)).await.unwrap(),
        16_000
    );
    let fallback = resumed.set_context_cap(Some(0)).await.unwrap();
    assert_eq!(fallback, original_other_budget);
    assert_eq!(
        crate::session::Session::load("session_context_cap_control")
            .unwrap()
            .context_cap,
        None
    );
}

#[tokio::test]
async fn set_reasoning_effort_does_not_wait_for_busy_agent_lock() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();

    let (provider, agent, client_event_tx, mut client_event_rx) =
        test_agent("session_busy_reasoning_effort").await;
    let busy_agent_lock = agent.lock().await;

    timeout(
        Duration::from_millis(100),
        handle_set_reasoning_effort(7, "low".to_string(), &agent, &client_event_tx),
    )
    .await
    .expect("reasoning effort changes must not wait for a busy agent mutex");

    assert!(client_event_rx.try_recv().is_err());

    drop(busy_agent_lock);

    let event = timeout(Duration::from_secs(1), client_event_rx.recv())
        .await
        .expect("deferred reasoning effort change should finish after agent is idle");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));
    assert!(matches!(
        event,
        Some(ServerEvent::ReasoningEffortChanged {
            id: 7,
            effort: Some(effort),
            model: None,
            error: None,
        }) if effort == "low"
    ));
}

#[tokio::test]
async fn set_model_does_not_wait_for_busy_agent_lock() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();

    let (provider, agent, client_event_tx, mut client_event_rx) =
        test_agent("session_busy_set_model").await;
    let busy_agent_lock = agent.lock().await;

    timeout(
        Duration::from_millis(100),
        handle_set_model(8, "test-model-b".to_string(), &agent, &client_event_tx),
    )
    .await
    .expect("model changes must not wait for a busy agent mutex");

    assert!(client_event_rx.try_recv().is_err());

    drop(busy_agent_lock);

    let event = timeout(Duration::from_secs(1), client_event_rx.recv())
        .await
        .expect("deferred model change should finish after agent is idle");
    assert_eq!(provider.model(), "test-model-b");
    assert_eq!(agent.lock().await.compaction_token_budget().await, 32_000);
    assert!(matches!(
        event,
        Some(ServerEvent::ModelChanged {
            id: 8,
            model,
            provider_name: Some(provider_name),
            error: None,
            ..
        }) if model == "test-model-b" && provider_name == "test-effort"
    ));
}

#[tokio::test]
async fn set_reasoning_effort_propagates_sibling_model_change() {
    struct SiblingEffortProvider {
        model: StdMutex<String>,
    }

    #[async_trait]
    impl Provider for SiblingEffortProvider {
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[ToolDefinition],
            _system: &str,
            _resume_session_id: Option<&str>,
        ) -> anyhow::Result<EventStream> {
            panic!("complete should not run in sibling effort test")
        }

        fn name(&self) -> &str {
            "antigravity"
        }

        fn model(&self) -> String {
            self.model.lock().expect("model lock").clone()
        }

        fn set_model(&self, model: &str) -> anyhow::Result<()> {
            *self.model.lock().expect("model lock") = model.to_string();
            Ok(())
        }

        fn available_models_for_switching(&self) -> Vec<String> {
            vec![
                "gemini-4-neon-low".to_string(),
                "gemini-4-neon-high".to_string(),
            ]
        }

        fn available_efforts(&self) -> Vec<&'static str> {
            vec!["low", "high", "swarm"]
        }

        fn reasoning_effort(&self) -> Option<String> {
            let model = self.model();
            model.rsplit('-').next().map(str::to_string)
        }

        fn set_reasoning_effort(&self, effort: &str) -> anyhow::Result<()> {
            *self.model.lock().expect("model lock") = format!("gemini-4-neon-{effort}");
            Ok(())
        }

        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(Self {
                model: StdMutex::new(self.model()),
            })
        }
    }

    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();

    let provider: Arc<dyn Provider> = Arc::new(SiblingEffortProvider {
        model: StdMutex::new("gemini-4-neon-low".to_string()),
    });
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let mut session = crate::session::Session::create_with_id(
        "session_sibling_effort_change".to_string(),
        None,
        None,
    );
    session.model = Some(provider.model());
    session.save_prepared().unwrap();
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider.clone(),
        registry,
        session,
        None,
    )));
    let (tx, mut rx) = mpsc::unbounded_channel();

    handle_set_reasoning_effort(11, "high".to_string(), &agent, &tx).await;

    let event = timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("effort change should emit event");
    assert!(matches!(
        event,
        Some(ServerEvent::ReasoningEffortChanged {
            id: 11,
            effort: Some(effort),
            model: Some(model),
            error: None,
        }) if effort == "high" && model == "gemini-4-neon-high"
    ));
    assert_eq!(provider.model(), "gemini-4-neon-high");
    assert_eq!(agent.lock().await.provider_model(), "gemini-4-neon-high");
    let saved = crate::session::Session::load("session_sibling_effort_change").unwrap();
    assert_eq!(saved.model.as_deref(), Some("gemini-4-neon-high"));
}

#[path = "provider_control_busy_tests/failover.rs"]
mod failover;
#[path = "provider_control_busy_tests/service_tier.rs"]
mod service_tier;
