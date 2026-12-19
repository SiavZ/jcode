// Purpose: Verify debug command session resolution and the debug message timeout environment override.
// Invariants: Resolution prefers a requested live session, never defaults to a dead current session, and ignores missing, empty, invalid or zero timeouts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_tests/debug_execution_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use crate::agent::Agent;
use crate::provider;
use crate::server::debug_command_exec::{debug_message_timeout_secs, resolve_debug_session};
use crate::tool::Registry;
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::Arc;
use tokio::sync::{Mutex as AsyncMutex, RwLock};

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvVarGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let lock = lock_env();
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self {
            _lock: lock,
            key,
            previous,
        }
    }

    fn remove(key: &'static str) -> Self {
        let lock = lock_env();
        let previous = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self {
            _lock: lock,
            key,
            previous,
        }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.previous {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

pub(super) struct TestProvider;

#[async_trait::async_trait]
impl provider::Provider for TestProvider {
    fn name(&self) -> &str {
        "test"
    }

    fn model(&self) -> String {
        "test".to_string()
    }

    fn available_models(&self) -> Vec<&'static str> {
        vec![]
    }

    fn available_models_display(&self) -> Vec<String> {
        vec![]
    }

    async fn prefetch_models(&self) -> anyhow::Result<()> {
        Ok(())
    }

    fn set_model(&self, _model: &str) -> anyhow::Result<()> {
        Ok(())
    }

    fn handles_tools_internally(&self) -> bool {
        false
    }

    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _session_id: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        Err(anyhow::anyhow!(
            "test provider complete should not be called in debug tests"
        ))
    }

    fn fork(&self) -> Arc<dyn provider::Provider> {
        Arc::new(TestProvider)
    }
}

async fn test_agent() -> Arc<AsyncMutex<Agent>> {
    let provider = Arc::new(TestProvider) as Arc<dyn provider::Provider>;
    let registry = Registry::new(provider.clone()).await;
    Arc::new(AsyncMutex::new(Agent::new(provider, registry)))
}

#[tokio::test]
async fn resolve_debug_session_uses_requested_session_when_present() {
    let agent = test_agent().await;
    let session_id = {
        let agent = agent.lock().await;
        agent.session_id().to_string()
    };
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let current = Arc::new(RwLock::new(String::new()));

    let (resolved_id, resolved_agent) =
        resolve_debug_session(&sessions, &current, Some(session_id.clone()))
            .await
            .expect("resolve requested session");

    assert_eq!(resolved_id, session_id);
    assert!(Arc::ptr_eq(&resolved_agent, &agent));
}

#[tokio::test]
async fn resolve_debug_session_falls_back_to_current_session() {
    let agent = test_agent().await;
    let session_id = {
        let agent = agent.lock().await;
        agent.session_id().to_string()
    };
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let current = Arc::new(RwLock::new(session_id.clone()));

    let (resolved_id, resolved_agent) = resolve_debug_session(&sessions, &current, None)
        .await
        .expect("resolve current session");

    assert_eq!(resolved_id, session_id);
    assert!(Arc::ptr_eq(&resolved_agent, &agent));
}

#[tokio::test]
async fn resolve_debug_session_uses_only_session_when_singleton() {
    let agent = test_agent().await;
    let session_id = {
        let agent = agent.lock().await;
        agent.session_id().to_string()
    };
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let current = Arc::new(RwLock::new(String::new()));

    let (resolved_id, _) = resolve_debug_session(&sessions, &current, None)
        .await
        .expect("resolve single session");

    assert_eq!(resolved_id, session_id);
}

#[tokio::test]
async fn resolve_debug_session_never_defaults_to_a_dead_current_session() {
    // Issue #1650: the recorded current session can be a temporary id a
    // client abandoned by resuming another session.
    let agent = test_agent().await;
    let live_id = {
        let agent = agent.lock().await;
        agent.session_id().to_string()
    };
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(live_id.clone(), agent.clone())]),
    ));
    let current = Arc::new(RwLock::new("session_ox_dead".to_string()));

    let (resolved_id, resolved_agent) = resolve_debug_session(&sessions, &current, None)
        .await
        .expect("a sole live session is the default");
    assert_eq!(resolved_id, live_id);
    assert!(Arc::ptr_eq(&resolved_agent, &agent));

    let other = test_agent().await;
    let other_id = {
        let agent = other.lock().await;
        agent.session_id().to_string()
    };
    sessions
        .register_new(other_id.clone(), other)
        .await
        .unwrap();
    let err = match resolve_debug_session(&sessions, &current, None).await {
        Ok((id, _)) => panic!("ambiguous default resolved to {id}"),
        Err(err) => err.to_string(),
    };
    assert!(err.contains("session_ox_dead"), "{err}");
    assert!(err.contains(&live_id) && err.contains(&other_id), "{err}");
}

#[tokio::test]
async fn resolve_debug_session_errors_for_unknown_or_missing_session() {
    let agent_a = test_agent().await;
    let id_a = {
        let agent = agent_a.lock().await;
        agent.session_id().to_string()
    };
    let agent_b = test_agent().await;
    let id_b = {
        let agent = agent_b.lock().await;
        agent.session_id().to_string()
    };

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(id_a.clone(), agent_a), (id_b.clone(), agent_b)]),
    ));
    let current = Arc::new(RwLock::new(String::new()));

    let unknown = resolve_debug_session(&sessions, &current, Some("missing".to_string())).await;
    let unknown_err = match unknown {
        Ok(_) => panic!("expected unknown session to error"),
        Err(err) => err,
    };
    assert!(unknown_err.to_string().contains("Unknown session_id"));

    let missing = resolve_debug_session(&sessions, &current, None).await;
    let missing_err = match missing {
        Ok(_) => panic!("expected missing active session to error"),
        Err(err) => err,
    };
    assert!(missing_err.to_string().contains("No active session found"));
}

#[test]
fn debug_message_timeout_secs_reads_valid_env_values() {
    let _guard = EnvVarGuard::set("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS", "17");
    assert_eq!(debug_message_timeout_secs(), Some(17));
}

#[test]
fn debug_message_timeout_secs_ignores_missing_empty_invalid_and_zero() {
    let _guard = EnvVarGuard::remove("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS");
    assert_eq!(debug_message_timeout_secs(), None);
    drop(_guard);

    let _guard = EnvVarGuard::set("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS", "   ");
    assert_eq!(debug_message_timeout_secs(), None);
    drop(_guard);

    let _guard = EnvVarGuard::set("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS", "abc");
    assert_eq!(debug_message_timeout_secs(), None);
    drop(_guard);

    let _guard = EnvVarGuard::set("JCODE_DEBUG_MESSAGE_TIMEOUT_SECS", "0");
    assert_eq!(debug_message_timeout_secs(), None);
}
