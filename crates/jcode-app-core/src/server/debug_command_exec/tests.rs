// Purpose: Verify agent context inspection, self-dev reload and cancel debug commands with a fake provider.
// Invariants: Inspect context without inference or agent locking and return promptly from reload and cancel while the agent is busy.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_command_exec/tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::{DebugInterruptContext, execute_debug_command};
use crate::agent::Agent;
use crate::provider::{EventStream, Provider};
use crate::tool::Registry;
use anyhow::Result;
use async_trait::async_trait;
use jcode_agent_runtime::InterruptSignal;
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, RwLock};

/// Serialize env mutation on the *shared* process-wide test lock.
///
/// Env vars are per-process, so a private mutex here would only exclude
/// other tests in this module while racing every other test that mutates
/// the environment (notably the `IsolatedHome` users in `reload_recovery`,
/// which set `JCODE_HOME` under `storage::lock_test_env`). Two mutexes
/// guarding one global serialize nothing, which showed up as a rotating set
/// of failures under `cargo test` that all passed with `--test-threads=1`
/// (issue #593). Everything touching the environment must share one lock.
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvGuard {
    key: &'static str,
    original: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let original = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, original }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(value) = &self.original {
            crate::env::set_var(self.key, value);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

struct TestProvider;

#[async_trait]
impl Provider for TestProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(
            "test provider complete should not be called in debug command tests"
        ))
    }

    fn name(&self) -> &str {
        "test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

#[tokio::test]
async fn debug_agent_context_inspects_modes_without_inference_or_locking() {
    let _env_lock = lock_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path().to_str().unwrap());
    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new_with_initial_working_dir(provider, registry, home.path().to_str());
    agent.set_system_prompt("debug context sentinel");
    let agent = Arc::new(AsyncMutex::new(agent));
    let jobs = Arc::new(RwLock::new(HashMap::new()));
    let before = agent.lock().await.debug_info()["session"].clone();
    for _ in 0..2 {
        let output =
            execute_debug_command(agent.clone(), "agent:context", jobs.clone(), None, None)
                .await
                .unwrap();
        let context: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(context["mode"], "regular");
        assert_eq!(context["system_prompt"]["static"], "debug context sentinel");
        assert_eq!(context["system_prompt"]["dynamic"], "");
        assert_eq!(context["tools_locked"], false);
        assert!(context["locked_tool_names"].is_null());
        assert_eq!(context["effective_tools"], context["current_tools"]);
        assert_eq!(agent.lock().await.debug_info()["session"], before);
    }
    let output = execute_debug_command(
        agent.clone(),
        "agent:context:prepare",
        jobs.clone(),
        None,
        None,
    )
    .await
    .unwrap();
    let prepared: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(prepared["tools_locked"], true);
    assert_eq!(prepared["prepared_tools"], prepared["effective_tools"]);
    let inspected = agent.lock().await.debug_context().await;
    assert_eq!(inspected["effective_tools"], prepared["prepared_tools"]);
    assert_eq!(
        inspected["locked_tool_names"],
        prepared["locked_tool_names"]
    );
    agent.lock().await.set_canary("self-dev");
    assert_eq!(agent.lock().await.debug_context().await["mode"], "cli");

    let desktop = home.path().join("desktop-checkout");
    std::fs::create_dir_all(desktop.join("crates/jcode-desktop-ui/src")).unwrap();
    std::fs::write(
        desktop.join("Cargo.toml"),
        "[package]\nname = \"jcode-desktop\"\n",
    )
    .unwrap();
    std::fs::write(
        desktop.join("crates/jcode-desktop-ui/Cargo.toml"),
        "[package]\nname = \"jcode-desktop-ui\"\n",
    )
    .unwrap();
    agent
        .lock()
        .await
        .set_working_dir(desktop.to_str().unwrap());
    let context = agent.lock().await.debug_context().await;
    assert_eq!(
        context["mode"], "desktop",
        "Desktop takes priority over canary"
    );
    assert_eq!(context["tools_locked"], false);
}

#[tokio::test]
async fn debug_tool_selfdev_reload_returns_promptly_for_direct_execution() {
    let _env_lock = lock_env();
    let _test_session = EnvGuard::set("JCODE_TEST_SESSION", "1");
    let _debug_control = EnvGuard::set("JCODE_DEBUG_CONTROL", "1");

    let repo = tempfile::tempdir().expect("repo fixture");
    std::fs::create_dir(repo.path().join(".git")).expect("git marker");
    std::fs::write(
        repo.path().join("Cargo.toml"),
        "[package]\nname = \"jcode\"\n",
    )
    .expect("manifest");
    let _repo = EnvGuard::set(
        "JCODE_REPO_DIR",
        repo.path().to_str().expect("UTF-8 fixture"),
    );

    let mut reload_rx = crate::server::subscribe_reload_signal_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    registry.register_selfdev_tools().await;

    let mut agent = Agent::new(provider, registry);
    agent.set_canary("self-dev");
    let agent = Arc::new(AsyncMutex::new(agent));

    let debug_jobs = Arc::new(RwLock::new(HashMap::new()));
    let started = Instant::now();
    let ack_task = tokio::spawn(async move {
        loop {
            if let Some(signal) = reload_rx.borrow_and_update().clone() {
                crate::server::acknowledge_reload_signal(&signal);
                return;
            }
            reload_rx
                .changed()
                .await
                .expect("reload signal channel should remain open");
        }
    });
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        execute_debug_command(
            agent,
            r#"tool:selfdev {"action":"reload"}"#,
            debug_jobs,
            None,
            None,
        ),
    )
    .await
    .expect("debug selfdev reload should not hang")
    .expect("debug selfdev reload should succeed");
    // Bound the ack wait: the reload must have emitted a signal for the
    // acker to observe. If a regression makes `do_reload` short-circuit
    // before `send_reload_signal` (e.g. the old "No binary found" path),
    // this would otherwise hang forever instead of failing the test.
    tokio::time::timeout(Duration::from_secs(2), ack_task)
        .await
        .expect("reload signal was never emitted (ack task hung)")
        .expect("reload ack task should complete");

    assert!(
        started.elapsed() < Duration::from_secs(2),
        "debug selfdev reload took too long"
    );
    assert!(
        output.contains("Reload acknowledged") || output.contains("Server is restarting now"),
        "expected reload acknowledgement output, got: {}",
        output
    );
}

#[tokio::test]
async fn debug_cancel_does_not_wait_for_busy_agent_lock() {
    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(AsyncMutex::new(Agent::new(provider, registry)));
    let session_id = agent.lock().await.session_id().to_string();

    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([(
        session_id.clone(),
        signal.clone(),
    )])));
    let soft_interrupt_queues = Arc::new(RwLock::new(HashMap::from([(
        session_id.clone(),
        queue.clone(),
    )])));

    let _busy_agent_lock = agent.lock().await;
    let output = tokio::time::timeout(
        Duration::from_millis(200),
        execute_debug_command(
            Arc::clone(&agent),
            "cancel",
            Arc::new(RwLock::new(HashMap::new())),
            None,
            Some(DebugInterruptContext {
                session_id,
                shutdown_signals,
                soft_interrupt_queues,
            }),
        ),
    )
    .await
    .expect("debug cancel should not block on the busy agent lock")
    .expect("debug cancel should succeed");

    assert!(output.contains("cancel_queued"));
    assert!(signal.is_set());
    let pending = queue.lock().expect("queue lock should not be poisoned");
    assert_eq!(pending.len(), 1);
    assert!(pending[0].urgent);
}
