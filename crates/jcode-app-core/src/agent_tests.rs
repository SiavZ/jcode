// Purpose: Provide shared compaction providers, MCP tools and transcript helpers for agent tests.
// Invariants: Keep fake account bindings and native compaction streams deterministic and isolate the registered scenarios under cfg(test).
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent_tests/cache_session_affinity.rs
// ├── crates/jcode-app-core/src/agent_tests/compile_remote.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency_construction.rs
// ├── crates/jcode-app-core/src/agent_tests/deferred_tools.rs
// ├── crates/jcode-app-core/src/agent_tests/delivery_commit.rs
// ├── crates/jcode-app-core/src/agent_tests/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/agent_tests/guardrail_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/interrupt_delivery.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_exposure.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_remote_cache.rs
// ├── crates/jcode-app-core/src/agent_tests/memory_history.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/native_compaction.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/prompt_state.rs
// ├── crates/jcode-app-core/src/agent_tests/response_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/retention_readiness.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent_tests/sdk_prompt_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/agent_tests/session_restore.rs
// ├── crates/jcode-app-core/src/agent_tests/stream_events.rs
// ├── crates/jcode-app-core/src/agent_tests/stream_routes.rs
// ├── crates/jcode-app-core/src/agent_tests/system_prompt_reminder.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_policy.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-app-core/src/agent_tests_additional_tests.rs
// ├── crates/jcode-app-core/src/agent_tests_credential_route_tests.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent_tests/cache_session_affinity.rs
// ├── crates/jcode-app-core/src/agent_tests/compile_remote.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency_construction.rs
// ├── crates/jcode-app-core/src/agent_tests/deferred_tools.rs
// ├── crates/jcode-app-core/src/agent_tests/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/agent_tests/guardrail_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/interrupt_delivery.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_exposure.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_remote_cache.rs
// ├── crates/jcode-app-core/src/agent_tests/memory_history.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route/serverless_relay.rs
// ├── crates/jcode-app-core/src/agent_tests/native_compaction.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/prompt_state.rs
// ├── crates/jcode-app-core/src/agent_tests/response_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/retention_readiness.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent_tests/sdk_prompt_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/agent_tests/session_restore.rs
// ├── crates/jcode-app-core/src/agent_tests/soft_interrupt_images.rs
// ├── crates/jcode-app-core/src/agent_tests/stream_events.rs
// ├── crates/jcode-app-core/src/agent_tests/stream_routes.rs
// ├── crates/jcode-app-core/src/agent_tests/system_prompt_reminder.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_policy.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-app-core/src/agent_tests_additional_tests.rs
// └── crates/jcode-app-core/src/agent_tests_credential_route_tests.rs
use super::*;
use crate::agent::environment::EnvSnapshotDetail;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::tool::Registry;
use crate::tool::ToolOutput;
use async_trait::async_trait;
use tokio::sync::mpsc as tokio_mpsc;
use tokio_stream::wrappers::ReceiverStream;

#[path = "agent_tests/native_agent_route.rs"]
mod native_agent_route;

#[path = "agent_tests/cache_session_affinity.rs"]
mod cache_session_affinity;

#[path = "agent_tests/concurrency.rs"]
mod concurrency;
#[path = "agent_tests/concurrency_construction.rs"]
mod concurrency_construction;
#[path = "agent_tests/rewind.rs"]
mod rewind;
#[path = "agent_tests/tool_streaming.rs"]
mod tool_streaming;

#[path = "agent_tests/desktop_selfdev.rs"]
mod desktop_selfdev;

#[path = "agent_tests/compile_remote.rs"]
mod compile_remote;

#[path = "agent_tests/session_accounts.rs"]
mod session_accounts;

#[path = "agent_tests/mcp_remote_cache.rs"]
mod mcp_remote_cache;

#[path = "agent_tests/system_prompt_reminder.rs"]
mod system_prompt_reminder;

#[path = "agent_tests/network_disconnect_recovery.rs"]
mod network_disconnect_recovery;

#[path = "agent_tests/deferred_tools.rs"]
mod deferred_tools;

#[path = "agent_tests_credential_route_tests.rs"]
mod credential_route_tests;

#[path = "agent_tests_additional_tests.rs"]
mod additional_working_directory_moves_preserve_first_active_session_origin;

#[cfg(unix)]
#[path = "agent_tests/delivery_commit.rs"]
mod delivery_commit;
#[path = "agent_tests/guardrail_recovery.rs"]
mod guardrail_recovery;
#[path = "agent_tests/interrupt_delivery.rs"]
mod interrupt_delivery;
#[path = "agent_tests/mcp_exposure.rs"]
mod mcp_exposure;
#[path = "agent_tests/memory_history.rs"]
mod memory_history;
#[path = "agent_tests/native_compaction.rs"]
mod native_compaction;
#[path = "agent_tests/prompt_state.rs"]
mod prompt_state;
#[path = "agent_tests/response_recovery_tests.rs"]
mod response_recovery_tests;
#[path = "agent_tests/retention_readiness.rs"]
mod retention_readiness;
#[path = "agent_tests/sdk_prompt_tests.rs"]
mod sdk_prompt_tests;
#[path = "agent_tests/session_restore.rs"]
mod session_restore;
#[path = "agent_tests/stream_events.rs"]
mod stream_events;
#[path = "agent_tests/stream_routes.rs"]
mod stream_routes;
#[path = "agent_tests/tool_policy.rs"]
mod tool_policy;

struct NativeAutoCompactionProvider;

struct BoundSavedAccountProvider;

#[async_trait]
impl Provider for BoundSavedAccountProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        panic!("metadata test must not send a request")
    }
    fn name(&self) -> &str {
        "OpenAI"
    }
    fn oauth_account_label(&self) -> Option<String> {
        Some("work".to_string())
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

struct NativeCompactionStreamProvider;

fn content_text(content: &[ContentBlock]) -> &str {
    match content.first() {
        Some(ContentBlock::Text { text, .. }) => text,
        _ => "",
    }
}

fn message_text(message: &Message) -> &str {
    content_text(&message.content)
}

#[async_trait]
impl Provider for NativeAutoCompactionProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (_tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(1);
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "openai"
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn uses_jcode_compaction(&self) -> bool {
        false
    }

    fn context_window(&self) -> usize {
        1_000
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }

    async fn complete_simple(&self, _prompt: &str, _system: &str) -> Result<String> {
        Ok("manual summary from native-auto provider".to_string())
    }

    async fn complete_simple_with_usage(
        &self,
        prompt: &str,
        system: &str,
    ) -> Result<(String, jcode_provider_core::SimpleCompletionUsage)> {
        Ok((
            self.complete_simple(prompt, system).await?,
            jcode_provider_core::SimpleCompletionUsage::default(),
        ))
    }
}

#[async_trait]
impl Provider for NativeCompactionStreamProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(4);
        tokio::spawn(async move {
            // Response usage is deliberately far below the provider-reported
            // pre-compaction size so a regression that relabels usage as
            // `pre_tokens` is caught (#1178).
            let _ = tx
                .send(Ok(StreamEvent::TokenUsage {
                    input_tokens: Some(24_000),
                    output_tokens: Some(10),
                    cache_read_input_tokens: None,
                    cache_creation_input_tokens: None,
                }))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::Compaction {
                    trigger: "openai_native".to_string(),
                    pre_tokens: Some(80_000),
                    openai_encrypted_content: Some("enc_native_test".to_string()),
                }))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".to_string()),
                }))
                .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "openai"
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn uses_jcode_compaction(&self) -> bool {
        false
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

/// A trivial tool used to simulate an MCP tool registering on the registry
/// after the agent has already locked its tool snapshot.
struct FakeMcpTool {
    name: String,
}

#[async_trait]
impl crate::tool::Tool for FakeMcpTool {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        "fake mcp tool"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object"})
    }
    async fn execute(
        &self,
        _input: serde_json::Value,
        _ctx: crate::tool::ToolContext,
    ) -> anyhow::Result<ToolOutput> {
        Ok(ToolOutput::new("ok"))
    }
}

struct VerboseFakeMcpTool {
    name: String,
    description: String,
}

#[async_trait]
impl crate::tool::Tool for VerboseFakeMcpTool {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {"value": {"type": "string"}}
        })
    }
    async fn execute(
        &self,
        _input: serde_json::Value,
        _ctx: crate::tool::ToolContext,
    ) -> anyhow::Result<ToolOutput> {
        Ok(ToolOutput::new("ok"))
    }
}

async fn register_fake_deferred_mcp_surface(registry: &Registry) {
    let manager = Arc::new(tokio::sync::RwLock::new(
        crate::mcp::McpManager::with_config(Default::default()),
    ));
    registry
        .register(
            "mcp".into(),
            Arc::new(
                crate::tool::mcp::McpManagementTool::new(manager.clone())
                    .with_registry(registry.clone()),
            ),
        )
        .await;
    registry
        .register(
            "mcp_search".into(),
            Arc::new(
                crate::tool::mcp::McpSearchTool::new(manager.clone())
                    .with_registry(registry.clone()),
            ),
        )
        .await;
    registry
        .register(
            "mcp_call".into(),
            Arc::new(crate::tool::mcp::McpCallTool::new(manager).with_registry(registry.clone())),
        )
        .await;
}

async fn agent_with_fake_mcp_surface(
    mode: crate::config::McpToolsMode,
    _threshold: usize,
) -> Agent {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    registry
        .register(
            "mcp__test__verbose".to_string(),
            Arc::new(VerboseFakeMcpTool {
                name: "verbose".to_string(),
                description: "large MCP definition ".repeat(32),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = mode;
    agent
}

/// Test provider advertising provider-native deferred tool loading.
/// Provider whose deferred-loading capability can flip, like a mid-session
/// switch between Claude and a non-native route.
struct SwitchableDeferredProvider(Arc<std::sync::atomic::AtomicBool>);

#[async_trait]
impl Provider for SwitchableDeferredProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (_tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(1);
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "switchable"
    }

    fn supports_deferred_tools(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(Arc::clone(&self.0)))
    }
}

fn transcript_texts(agent: &Agent) -> Vec<String> {
    agent
        .session
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            ContentBlock::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn inline_html_is_eager_only_for_issuing_client_even_with_locked_tools() {
    use crate::tool::inline_html::{ISSUER, NAME};
    let _guard = crate::storage::lock_test_env();
    let mut agent = agent_with_fake_mcp_surface(crate::config::McpToolsMode::Auto, 0).await;
    for (issuer, expected) in [
        (None, false),
        (Some(agent.session.id.clone()), true),
        (None, false),
        (Some("other-session".to_owned()), false),
    ] {
        let tools = ISSUER.scope(issuer, agent.tool_definitions()).await;
        let previews: Vec<_> = tools.iter().filter(|t| t.name == NAME).collect();
        assert_eq!(previews.len(), usize::from(expected));
        assert!(previews.iter().all(|t| !t.defer_loading));
    }
}
