// Purpose: Track tool receipts, keepalives, cancellation and rollback state for active responses.
// Invariants: Reject duplicate execution and preserve already claimed tool IDs across draft rollback.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/open_work.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/continuation.rs
// ├── crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_access.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use super::STREAM_KEEPALIVE_PONG_ID;
use super::{
    Agent, ContentBlock, HashMap, InterruptSignal, Role, StreamError, StreamEvent, ToolCall,
};
use crate::network_retry::INFERENCE_NO_REPLAY;
use crate::protocol::ServerEvent;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{self, MissedTickBehavior};

mod usage;
pub(super) use usage::StreamUsageRecorder;

#[derive(Default)]
pub(super) struct ToolReceipts {
    native: crate::network_retry::NativeToolRequests,
    claimed: std::collections::HashSet<String>,
}

impl ToolReceipts {
    /// SDK errors are receipts too. They are never permission to run the same
    /// action locally, even if the provider supplies another start frame.
    pub(super) fn observe(&mut self, event: &StreamEvent, ended: bool) -> anyhow::Result<()> {
        match event {
            StreamEvent::ToolInputDelta(_)
            | StreamEvent::ToolInputDeltaFor { .. }
            | StreamEvent::ToolUseEnd
            | StreamEvent::ToolUseEndFor { .. }
            | StreamEvent::RetryRollback { .. }
                if ended =>
            {
                anyhow::bail!("{INFERENCE_NO_REPLAY}: draft continued after message completion")
            }
            StreamEvent::ToolUseStart { id, .. } => anyhow::ensure!(
                !ended && !id.trim().is_empty() && !self.claimed.contains(id),
                "{INFERENCE_NO_REPLAY}: late, empty or previously executed tool ID"
            ),
            StreamEvent::NativeToolCall { request_id: id, .. } => anyhow::ensure!(
                !ended && !id.trim().is_empty() && self.claimed.insert(id.clone()),
                "{INFERENCE_NO_REPLAY}: late, empty or duplicate native tool call"
            ),
            // SessionId and MessageEnd may precede an SDK tool receipt.
            StreamEvent::ToolResult {
                tool_use_id: id, ..
            } => anyhow::ensure!(
                !id.trim().is_empty() && self.claimed.insert(id.clone()),
                "{INFERENCE_NO_REPLAY}: empty or duplicate tool receipt"
            ),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn finish_attempt(
        &mut self,
        provider: &dyn crate::provider::Provider,
        calls: &mut Vec<ToolCall>,
        ended: bool,
        incomplete: bool,
        stop_reason: Option<&str>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            ended,
            "{INFERENCE_NO_REPLAY}: stream ended before message completion"
        );
        crate::network_retry::validate_tool_call_ids(calls)?;
        // An agent may relay unmatched display-only tool rows. They are never
        // instructions for the outer loop or part of its next prompt.
        if provider.owns_agent_loop() || provider.relays_remote_agent_activity() {
            calls.clear();
            return Ok(());
        }
        if provider.handles_tools_internally() {
            calls.retain(|tc| super::JCODE_NATIVE_TOOLS.contains(&tc.name.as_str()));
        }
        if stop_reason.is_some_and(Agent::should_continue_after_stop_reason) {
            // A truncated batch is a draft, even when some siblings parsed.
            // The normal bounded continuation resumes without executing it.
            calls.clear();
            return Ok(());
        }
        anyhow::ensure!(
            !incomplete,
            "{INFERENCE_NO_REPLAY}: unfinished tool call at message completion"
        );
        if !calls.is_empty() {
            anyhow::ensure!(
                !Agent::is_guardrail_stop_reason(stop_reason)
                    && !stop_reason.is_some_and(|reason| {
                        let reason = reason.to_ascii_lowercase();
                        reason.contains("cancel") || reason.contains("error")
                    }),
                "{INFERENCE_NO_REPLAY}: tool calls in a stopped response"
            );
        }
        // A malformed call is never executed and may legitimately be repaired.
        for tc in calls.iter().filter(|tc| tc.validation_error().is_none()) {
            anyhow::ensure!(
                self.claimed.insert(tc.id.clone()),
                "{INFERENCE_NO_REPLAY}: tool call already has a receipt"
            );
        }
        Ok(())
    }
}

impl Agent {
    pub(super) async fn run_native_callback(
        &mut self,
        receipts: &mut ToolReceipts,
        request_id: String,
        tool_name: String,
        input: serde_json::Value,
    ) -> anyhow::Result<()> {
        use super::{NativeToolResult, ToolContext, ToolExecutionMode};
        use anyhow::Context;
        anyhow::ensure!(
            !self.provider.owns_agent_loop(),
            "{INFERENCE_NO_REPLAY}: unexpected native tool request from an agent"
        );
        let sender = receipts
            .native
            .claim(&request_id, self.provider.native_result_sender())?;
        // Do not execute if the provider cannot receive even one more result.
        let permit = sender.try_reserve().context(INFERENCE_NO_REPLAY)?;
        // Successful native callbacks need not leave a ToolUse in history.
        self.auto_poke_guard = Default::default();
        let result = if !input.is_object() || tool_name.trim().is_empty() {
            NativeToolResult::error(request_id, "Invalid native tool request".into())
        } else if let Err(error) = self.validate_tool_allowed(&tool_name) {
            NativeToolResult::error(request_id, error.to_string())
        } else {
            let ctx = ToolContext {
                session_id: self.session.id.clone(),
                message_id: self.session.id.clone(),
                tool_call_id: jcode_provider_core::native_tool_call_id(&request_id).to_owned(),
                working_dir: self.working_dir().map(std::path::PathBuf::from),
                stdin_request_tx: self.stdin_request_tx.clone(),
                graceful_shutdown_signal: Some(self.graceful_shutdown.clone()),
                execution_mode: ToolExecutionMode::AgentTurn,
            };
            crate::telemetry::record_tool_call();
            let output = tokio::select! {
                biased;
                _ = self.graceful_shutdown.notified() => anyhow::bail!("{INFERENCE_NO_REPLAY}: native tool cancelled"),
                _ = sender.closed() => anyhow::bail!("{INFERENCE_NO_REPLAY}: native tool receiver closed"),
                output = super::turn_streaming_mpsc::execute_with_background(
                    self.registry.clone(), tool_name.clone(), input.clone(), ctx, self.soft_interrupt_queue(),
                ) => output,
            };
            match output {
                // Keep the tool's images for the SDK bridge too.
                Ok(output) => NativeToolResult::from_tool_output(request_id, output),
                Err(mut error) => {
                    crate::telemetry::record_tool_failure();
                    if error.is::<crate::tool::remote_exec::UnknownToolOutcome>() {
                        let (_, blocks) = super::tool_error_result(&request_id, &mut error);
                        self.add_message(
                            Role::Assistant,
                            vec![super::ContentBlock::ToolUse {
                                id: request_id,
                                name: tool_name,
                                input,
                                thought_signature: None,
                            }],
                        );
                        self.add_message(Role::User, blocks);
                        self.checkpoint_stopped_tools()?;
                        return Err(error);
                    }
                    NativeToolResult::error(request_id, error.to_string())
                }
            }
        };
        anyhow::ensure!(
            !sender.is_closed(),
            "{INFERENCE_NO_REPLAY}: native result receiver closed"
        );
        permit.send(result);
        Ok(())
    }

    /// Once a remote effect is uncertain, preserve the error for the user,
    /// close unstarted sibling calls and stop instead of asking the model to
    /// solve a transport problem by potentially repeating the command.
    pub(super) fn checkpoint_stopped_tools(&mut self) -> anyhow::Result<()> {
        self.repair_missing_tool_outputs();
        self.session
            .save()
            .map_err(|e| e.context(INFERENCE_NO_REPLAY))
    }

    pub(super) fn checkpoint_receipts(
        &mut self,
        text: &mut String,
        calls: &mut Vec<ToolCall>,
        results: &mut std::collections::HashMap<String, (String, bool)>,
        events: Option<&crate::stream_batching::BatchingSender>,
    ) -> anyhow::Result<()> {
        if results.is_empty() {
            return Ok(());
        }
        crate::network_retry::validate_tool_call_ids(calls)?;
        let round = super::take_relayed_round(text, calls, results, |call, output| {
            output.images = self.provider.take_relayed_tool_images(call, &output.output);
            if let Some(tx) = events
                && !output.images.is_empty()
            {
                let images =
                    super::tool_output_side_pane_images(&call.id, &call.name, &call.input, output);
                let _ = tx.send(ServerEvent::SidePaneImages {
                    session_id: self.session.id.clone(),
                    images,
                });
            }
        });
        if let Some((assistant, user)) = round {
            self.add_message(Role::Assistant, assistant);
            self.add_message(Role::User, user);
            self.session
                .save()
                .map_err(|e| e.context(INFERENCE_NO_REPLAY))?;
        }
        Ok(())
    }

    /// An error of a provider that runs its own tools: the prompt must not be
    /// sent again, because tools may have run. An account that hit its limit
    /// before any tool did no work, so another account may run the turn.
    pub(super) fn fence_internal_tool_error(
        error: anyhow::Error,
        committed: bool,
    ) -> anyhow::Error {
        let limit = jcode_provider_core::classify_account_usage_limit(&format!("{error:#}"));
        if !committed && limit.is_some() {
            return error;
        }
        error.context(INFERENCE_NO_REPLAY)
    }

    /// A provider can fail via either the stream's Result or an Error event.
    /// Both must pass the same ownership, retry, and compaction checks.
    pub(super) fn prepare_stream_item(
        &mut self,
        item: anyhow::Result<StreamEvent>,
        committed: bool,
        text: &mut String,
        calls: &mut Vec<ToolCall>,
        results: &mut std::collections::HashMap<String, (String, bool)>,
        events: Option<&crate::stream_batching::BatchingSender>,
    ) -> anyhow::Result<StreamEvent> {
        let item = match item {
            // Server failover also refuses a resend once tools ran in this stream.
            Ok(StreamEvent::Error {
                message,
                retry_after_secs,
            }) => Err(StreamError::new(message, retry_after_secs)
                .with_side_effects(committed)
                .into()),
            other => other,
        };
        // A relay stream spans many individual inferences. A rollback only
        // replaces the latest, never any earlier completed tool work.
        if !results.is_empty() {
            self.checkpoint_receipts(text, calls, results, events)?;
        }
        if (committed || self.provider.handles_tools_internally())
            && !self.provider.relays_remote_agent_activity()
        {
            match item {
                Err(error) => return Err(Self::fence_internal_tool_error(error, committed)),
                Ok(StreamEvent::RetryRollback { .. }) => anyhow::bail!(
                    "{}: rejected rollback after execution",
                    crate::network_retry::INFERENCE_NO_REPLAY
                ),
                _ => {}
            }
        }
        item
    }
}

pub(super) fn stream_interruption(error: &anyhow::Error) -> Option<String> {
    if error
        .downcast_ref::<StreamError>()
        .is_some_and(|e| e.retry_after_secs.is_some())
    {
        return None;
    }
    crate::network_retry::classify_network_interruption(error.as_ref())
}

fn stream_keepalive_interval() -> Duration {
    if cfg!(test) {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(30)
    }
}

pub(super) fn stream_keepalive_ticker() -> time::Interval {
    let interval = stream_keepalive_interval();
    let mut ticker = time::interval_at(time::Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticker
}

pub(super) fn send_stream_keepalive_mpsc(event_tx: &mpsc::UnboundedSender<ServerEvent>) {
    let _ = event_tx.send(ServerEvent::Pong {
        id: STREAM_KEEPALIVE_PONG_ID,
        native_ssh_protocol: None,
        capabilities: Vec::new(),
        user_connected_session_ids: None,
        user_connected_session_dirs: None,
    });
}

// Prefer cancellation even when the provider has another event ready.
pub(super) async fn wait_for_provider<T>(
    cancel: &InterruptSignal,
    future: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = cancel.notified() => None,
        result = future => Some(result),
    }
}

pub(super) enum StreamOutcome {
    Complete,
    Retry,
    Cancelled,
}

pub(super) enum EventAction {
    Next,
    End,
    Error(String, Option<u64>),
}

#[derive(Default)]
pub(super) struct ContinuationCounts {
    pub(super) incomplete_continuations: u32,
    pub(super) empty_post_tool_continuations: u32,
    pub(super) fable_guardrail_reconsiderations: u32,
    pub(super) consecutive_malformed_tool_rounds: u32,
}

/// Evidence for one provider response, retained through history and tool execution.
#[derive(Default)]
pub(super) struct StreamRound {
    pub(super) text_content: String,
    /// Reply text a mid-turn steer moved into history; a headless caller still gets it.
    pub(super) answered_before_steer: Vec<String>,
    pub(super) tool_calls: Vec<ToolCall>,
    pub(super) current_tool: Option<String>,
    pub(super) streaming_tools: HashMap<String, (ToolCall, String)>,
    pub(super) generated_image_contexts: Vec<Vec<ContentBlock>>,
    pub(super) saw_message_end: bool,
    pub(super) stop_reason: Option<String>,
    pub(super) reasoning_content: String,
    pub(super) reasoning_signature: String,
    pub(super) provider_native_items: jcode_message_types::provider_native::ProviderNativeItems,
    pub(super) sdk_tool_results: HashMap<String, (String, bool)>,
    pub(super) openai_native_compaction: Option<(String, usize, Option<u64>, String)>,
    pub(super) executed_native_tool: bool,
    pub(super) ran_tools: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) open_work: super::open_work::OpenWork,
    pub(super) provider_name: String,
    pub(super) store_reasoning_content: bool,
}

impl StreamRound {
    pub(super) fn new(provider_name: String) -> Self {
        let store_reasoning_content =
            crate::provider::stores_reasoning_content_for_context(&provider_name);
        Self {
            provider_name,
            store_reasoning_content,
            ..Self::default()
        }
    }

    /// A round that reports its work to the turn `lease` stands for.
    pub(super) fn for_turn(provider_name: String, lease: &super::TurnLease) -> Self {
        Self {
            ran_tools: lease.ran_tools.clone(),
            open_work: lease.open_work.clone(),
            ..Self::new(provider_name)
        }
    }

    /// Whether sending the request again could repeat work. A tool that the
    /// provider runs may act before its result arrives, and a provider with
    /// its own agent loop may not report its tools at all.
    pub(super) fn may_have_acted(&self, provider: &dyn crate::provider::Provider) -> bool {
        self.executed_native_tool
            || self.saw_message_end
            || (provider.handles_tools_internally()
                && !provider.relays_remote_agent_activity()
                && (provider.owns_agent_loop()
                    || !self.tool_calls.is_empty()
                    || !self.streaming_tools.is_empty()))
    }

    // A replay discards output but cannot undo a native tool's side effects.
    pub(super) fn rollback(&mut self) {
        let drafts = self.tool_calls.iter().map(|call| &call.id);
        let drafts = drafts.chain(self.streaming_tools.keys());
        self.open_work.taken_back(drafts);
        self.text_content.clear();
        self.tool_calls.clear();
        self.current_tool = None;
        self.streaming_tools.clear();
        self.sdk_tool_results.clear();
        self.generated_image_contexts.clear();
        self.reasoning_content.clear();
        self.reasoning_signature.clear();
        self.provider_native_items.clear();
        self.openai_native_compaction = None;
        // Usage belongs to the discarded attempt, not its replacement: the
        // caller rolls back its `AttemptUsage` with this round.
        self.saw_message_end = false;
        self.stop_reason = None;
    }
}
