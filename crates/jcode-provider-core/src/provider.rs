// Purpose: Define the streaming provider contract and collect single-prompt results with usage, model attribution and errors.
// Invariants: Async hooks stay object safe. Rollback clears partial text and usage, and a guardrail stop fails the simple completion with its observed usage.
// Outbound module/file tree:
// crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider/runtime.rs
// ├── crates/jcode-provider-core/src/provider/settings.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/session_launch.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_dependency.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_metadata.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/overload.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-antigravity-runtime/src/session_restore_tests.rs
// ├── crates/jcode-provider-core/src/catalog_snapshot_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_context_report.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// └── crates/jcode-tui/src/tui/app/usage_reset.rs
use crate::{
    AccountPin, AccountProviderKind, CredentialMode, DEFAULT_CONTEXT_LIMIT,
    ModelCatalogRefreshSummary, ModelCatalogSnapshot, ModelMetadata, ModelRoute,
    NativeCompactionResult, NativeToolResultSender, PremiumMode, ProviderTask, ResolvedCredential,
    RouteSelection, ServingAuth, SessionLaunchContext, SimpleCompletionError,
    SimpleCompletionUsage, ToolApprovalBinding, context_limit_for_model_with_provider,
    is_listable_model_name, nonempty_response_model, summarize_model_catalog_refresh,
};
use anyhow::Result;
use async_trait::async_trait;
use futures::Stream;
use jcode_message_types::{
    ContentBlock, Message, Role, StreamEvent, ToolDefinition, messages_with_dynamic_system_context,
};
use std::pin::Pin;
use std::sync::Arc;

// Keep synchronous hooks on the same overridable trait. async_trait must see the async methods directly.
mod catalog;
mod runtime;
mod settings;

/// Stream of events from a provider.
pub type EventStream = Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send>>;

/// Provider trait for LLM backends.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Bind requests to a stable application session for provider-side affinity.
    /// This is distinct from a provider response id used to resume a stream.
    /// Backends without session-affinity support can retain the default no-op.
    fn set_session_id(&self, _session_id: &str) {}

    /// Set the workspace for a provider-owned agent runtime (for example ACP).
    /// Inference-only providers may ignore this hint.
    fn set_working_dir(&self, _dir: &std::path::Path) {}

    /// Whether the official provider runtime owns task planning and tool execution.
    /// Such backends receive user conversation input, not Jcode's inference
    /// prompt, tools, memory injections, or synthetic continuation requests.
    fn owns_agent_loop(&self) -> bool {
        false
    }

    /// Whether streamed reasoning and tool events only mirror a remote agent
    /// loop. The remote side executes the calls, the client mirrors receipts.
    fn relays_remote_agent_activity(&self) -> bool {
        false
    }

    /// Consume images already returned by the submitting device for this
    /// completed remote call. A text receipt alone never authorizes a file read.
    fn take_relayed_tool_images(
        &self,
        _call: &jcode_message_types::ToolCall,
        _receipt: &str,
    ) -> Vec<jcode_tool_types::ToolImage> {
        Vec::new()
    }

    /// Hand the agent's soft interrupt queue to a provider that owns the
    /// agent loop, so messages the user sends mid-turn can be forwarded into
    /// the remote loop instead of waiting for the whole turn to finish.
    fn set_soft_interrupt_queue(&self, _queue: jcode_agent_runtime::SoftInterruptQueue) {}

    /// Prepare provider-specific request state before the foreground completion.
    ///
    /// The default is intentionally a no-op. Implementations must not send user
    /// input through this hook or wait for a network warmup to finish.
    async fn prewarm(&self, _tools: &[ToolDefinition], _system_static: &str) {}

    /// Reject a known missing inference runtime before a relay submits a turn.
    /// Do not probe the model or change routes. A concrete runtime can be
    /// usable without a key or a populated model catalog.
    fn ensure_inference_ready(&self) -> Result<()> {
        Ok(())
    }

    /// Replace the upstream session on the same transcript. A provider with
    /// verified, undelivered input must leave it for the next turn to claim.
    async fn reset_native_session(&self) -> Result<()> {
        self.reset_conversation_state().await
    }

    /// Discard continuation state after the caller replaces conversation history.
    ///
    /// The caller must first finish or cancel the foreground stream, then await
    /// this hook before requesting another completion. Stateful providers must
    /// discard live conversation handles, resume cursors and seeded-history flags,
    /// including stale resume hints supplied by the caller. Model selection,
    /// credentials, account pins and other user settings must remain unchanged.
    /// Orchestrators must reset every instantiated runtime, including inactive
    /// ones that could otherwise resume the discarded history after a switch.
    /// A failing implementation must not permit stale continuation on a later
    /// completion. Stateless providers need no special handling.
    async fn reset_conversation_state(&self) -> Result<()> {
        Ok(())
    }

    /// Send messages and get a streaming response.
    /// resume_session_id: Optional session ID to resume a previous conversation (provider-specific).
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream>;

    /// Send messages with split system prompt for better caching.
    async fn complete_split(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let dynamic_messages = messages_with_dynamic_system_context(messages, system_dynamic);
        self.complete(&dynamic_messages, tools, system_static, resume_session_id)
            .await
    }

    catalog::catalog_methods!();

    /// Prefetch any dynamic model lists (default: no-op).
    async fn prefetch_models(&self) -> Result<()> {
        Ok(())
    }

    /// Whether cached model names lack capabilities needed by this provider.
    /// Allows startup to refresh legacy snapshots without fetching every
    /// provider's catalog unconditionally. Implementations must not block on
    /// async locks from this synchronous UI-facing probe.
    fn model_capabilities_need_refresh(&self) -> bool {
        false
    }

    /// Force-refresh model catalog data and return a before/after summary.
    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        self.prefetch_models().await?;
        let after_models = self.available_models_display();
        let after_routes = self.model_routes();
        Ok(summarize_model_catalog_refresh(
            before_models,
            after_models,
            before_routes,
            after_routes,
        ))
    }

    settings::settings_methods!();

    /// Invalidate any cached credentials.
    async fn invalidate_credentials(&self) {}

    runtime::runtime_methods!();

    /// Ask the provider to produce a native compaction artifact.
    async fn native_compact(
        &self,
        _messages: &[Message],
        _existing_summary_text: Option<&str>,
        _existing_openai_encrypted_content: Option<&str>,
    ) -> Result<NativeCompactionResult> {
        Err(anyhow::anyhow!(
            "This provider does not support native compaction"
        ))
    }

    runtime::session_methods!();

    /// Tasks owned by this runtime, including recent results. This must remain
    /// available while a foreground turn is running.
    async fn native_tasks(&self) -> Result<Vec<ProviderTask>> {
        Ok(Vec::new())
    }

    /// Stop one task in this runtime without interrupting the parent turn.
    async fn stop_native_task(&self, _task_id: &str, _run_id: &str) -> Result<()> {
        anyhow::bail!("This provider does not expose task controls")
    }

    /// Whether queued input `text` is only provider wakes with nothing left to
    /// show, to drop instead of running as a turn. Only Claude Code sends
    /// wakes and answers for its own; any other provider would read one as a
    /// prompt, so drops them all.
    fn is_stale_wake(&self, text: &str) -> bool {
        jcode_message_types::is_provider_wake(text)
    }

    /// The wakes in `text` come from an earlier daemon, and their turn did
    /// nothing before it waited for a limit reset: go on with that follow-up.
    fn take_back_wake(&self, _text: &str) {}

    /// Get a sender for native tool results (if the provider supports it).
    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        None
    }

    /// Whether the caller will execute NativeToolCall events and deliver results.
    /// Defaults to false in runtimes. Set before completing, never during a turn.
    fn set_host_tool_executor_available(&self, _available: bool) {}

    /// Drain any startup notices.
    fn drain_startup_notices(&self) -> Vec<String> {
        Vec::new()
    }

    /// Switch the active provider for the current session when supported.
    fn switch_active_provider_to(&self, _provider: &str) -> Result<()> {
        Err(anyhow::anyhow!(
            "This provider does not support active provider switching"
        ))
    }

    /// Simple completion that returns text directly (no streaming).
    async fn complete_simple(&self, prompt: &str, system: &str) -> Result<String> {
        collect_simple_completion(self, prompt, system)
            .await
            .map(|(text, _)| text)
    }

    /// Like [`Provider::complete_simple`], but also returns the provider-reported
    /// token usage so side calls (compaction summaries, memory sidecar) can be
    /// accounted for.
    ///
    /// Internal callers use this method, so a provider that customizes simple
    /// completion must override this method (and may override `complete_simple`
    /// to match). The default streams through `complete`.
    async fn complete_simple_with_usage(
        &self,
        prompt: &str,
        system: &str,
    ) -> Result<(String, SimpleCompletionUsage)> {
        collect_simple_completion(self, prompt, system).await
    }
}

impl ModelCatalogSnapshot {
    pub fn from_provider(provider: &dyn Provider) -> Self {
        provider.model_catalog_snapshot()
    }
}

/// Drive `Provider::complete` for a single user prompt and collect the text and
/// provider-reported usage.
pub async fn collect_simple_completion<P: Provider + ?Sized>(
    provider: &P,
    prompt: &str,
    system: &str,
) -> Result<(String, SimpleCompletionUsage)> {
    use futures::StreamExt;

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: prompt.to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    // Cache counter semantics belong to the API transport, not the reseller
    // or compute backend named by an UpstreamProvider event.
    let provider_name = provider.name().to_string();
    let model = provider.model();
    let response = provider.complete(&messages, &[], system, None).await?;
    let mut result = String::new();
    let mut usage = SimpleCompletionUsage {
        request_provider: Some(provider_name.clone()),
        requested_model: Some(model.clone()),
        ..Default::default()
    };
    tokio::pin!(response);

    let mut refusal = None;
    let failure = loop {
        let Some(event) = response.next().await else {
            match refusal {
                Some(reason) => {
                    break anyhow::anyhow!(
                        "simple completion stopped by provider guardrail (stop_reason={reason})"
                    );
                }
                None => return Ok((result, usage)),
            }
        };
        match event {
            Ok(StreamEvent::TextDelta(text)) => result.push_str(&text),
            Ok(StreamEvent::TextSuffixReplace { old_text, new_text }) => {
                jcode_message_types::replace_text_suffix(&mut result, &old_text, &new_text);
            }
            Ok(StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            }) => {
                usage.observe_cumulative(
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                );
            }
            Ok(StreamEvent::ResolvedModel { model }) => {
                if let Some(model) = nonempty_response_model(Some(&model)) {
                    usage.resolved_model = Some(model.to_owned());
                }
            }
            Ok(StreamEvent::RetryRollback { .. }) => {
                result.clear();
                refusal = None;
                usage.rollback_attempt();
            }
            Ok(StreamEvent::InputIncludesCache(inclusive)) => {
                usage.input_includes_cache.get_or_insert(inclusive);
            }
            Ok(StreamEvent::MessageEnd { stop_reason })
                if super::is_guardrail_stop_reason(stop_reason.as_deref()) =>
            {
                // Anthropic can report usage *after* MessageEnd. Drain the
                // trailer without accepting refusal text as a summary (#2089).
                refusal = stop_reason;
            }
            Ok(StreamEvent::Error { message, .. }) => break anyhow::anyhow!(message),
            Ok(_) => {}
            Err(source) => break source,
        }
    };
    Err(SimpleCompletionError::new(failure, usage, provider_name, model).into())
}
