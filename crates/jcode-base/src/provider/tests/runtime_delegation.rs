// Purpose: Verify Cursor native result forwarding, prewarm dispatch and new-session reconstruction.
// Invariants: Prewarm must reach only the active runtime without issuing a completion. Fresh forks must see changed defaults.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/runtime_delegation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

struct NativeBridgeProvider {
    tx: NativeToolResultSender,
}

#[async_trait::async_trait]
impl Provider for NativeBridgeProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        anyhow::bail!("native bridge provider must not complete")
    }

    fn name(&self) -> &'static str {
        "cursor"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            tx: self.tx.clone(),
        })
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.tx.clone())
    }
}

/// Regression: Cursor's AgentService only resumes a turn after the MCP tool
/// result is written back onto its stream. The agent loop reaches the runtime
/// through `MultiProvider`, so a `None` here silently dropped every result and
/// hung Cursor turns right after the local tool finished.
#[test]
fn cursor_native_result_sender_reaches_the_active_cursor_runtime() {
    let runtime = enter_test_runtime();
    runtime.block_on(async {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let provider = test_multi_provider_with_cursor();
        *provider
            .cursor
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(Arc::new(NativeBridgeProvider { tx }));

        let sender = provider
            .native_result_sender()
            .expect("Cursor must expose its native tool result bridge");
        sender
            .send(NativeToolResult::success(
                "stream:1:exec".to_string(),
                "ok".to_string(),
            ))
            .await
            .expect("send native result");
        let received = rx.recv().await.expect("runtime receives the result");
        assert_eq!(received.request_id, "stream:1:exec");
    });
}

struct PrewarmRecordingProvider {
    name: &'static str,
    prewarms: Arc<std::sync::atomic::AtomicUsize>,
    completions: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for PrewarmRecordingProvider {
    async fn prewarm(&self, _tools: &[ToolDefinition], _system_static: &str) {
        self.prewarms
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        self.completions
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        anyhow::bail!("recording provider must not complete")
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            name: self.name,
            prewarms: Arc::clone(&self.prewarms),
            completions: Arc::clone(&self.completions),
        })
    }
}

#[test]
fn prewarm_delegates_only_to_active_provider_without_completing() {
    let runtime = enter_test_runtime();
    runtime.block_on(async {
        let active_prewarms = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let inactive_prewarms = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let completions = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider = test_multi_provider_with_cursor();
        *provider
            .cursor
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(Arc::new(PrewarmRecordingProvider {
                name: "active",
                prewarms: Arc::clone(&active_prewarms),
                completions: Arc::clone(&completions),
            }));
        *provider
            .openai
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(Arc::new(PrewarmRecordingProvider {
                name: "inactive",
                prewarms: Arc::clone(&inactive_prewarms),
                completions: Arc::clone(&completions),
            }));

        provider.prewarm(&[], "static instructions").await;

        assert_eq!(active_prewarms.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            inactive_prewarms.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        assert_eq!(completions.load(std::sync::atomic::Ordering::SeqCst), 0);
    });
}

#[test]
fn new_session_fork_reloads_changed_config_provider_and_model() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        runtime.block_on(async {
            crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test");
            crate::env::set_var("OPENAI_API_KEY", "sk-openai-test");

            crate::config::Config::set_default_model(Some("claude-fable-5"), Some("anthropic-api"))
                .expect("save initial Claude default");
            let template = MultiProvider::new_fast();
            assert_eq!(template.name(), "Claude");
            assert_eq!(template.model(), "claude-fable-5");

            crate::config::Config::set_default_model(Some("gpt-5.5"), Some("openai-api"))
                .expect("save changed OpenAI default");

            let fresh = template.fork_for_new_session();
            assert_eq!(fresh.name(), "OpenAI");
            assert_eq!(fresh.model(), "gpt-5.5");
            assert_eq!(
                fresh.active_resolved_credential(),
                Some(jcode_provider_core::ResolvedCredential::ApiKey)
            );

            // Ordinary forks still preserve the existing session's selection.
            let preserved = template.fork();
            assert_eq!(preserved.name(), "Claude");
            assert_eq!(preserved.model(), "claude-fable-5");
        });
    });
}
