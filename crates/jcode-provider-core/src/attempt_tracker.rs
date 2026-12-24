// Purpose: Forward a single attempt in order and track visible output that requires rollback before a replay.
// Invariants: Finishing drains the forwarder. Dropping the guard aborts it and status-only events do not count as output.
// Outbound module/file tree:
// crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker/tests.rs
// ├── external: anyhow [runtime]
// ├── external: rand [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-core/src/attempt_tracker/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_persistent_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
//! Per-attempt stream output tracking for provider retry loops.
//!
//! Retry loops re-invoke a provider's `stream_response` with the same event
//! sender after a transient transport fault (e.g. TLS `BadRecordMac`, idle
//! timeout, connection reset). If the failed attempt already streamed output
//! to the consumer, blindly replaying the request duplicates that output.
//!
//! [`track_attempt_output`] wraps the outer sender for the duration of one
//! attempt and records whether any *replay-visible* event passed through. On a
//! retryable failure the loop can then emit [`StreamEvent::RetryRollback`] so
//! consumers discard the partial output before the replay streams in.
//!
//! Tool drafts are not executed until the agent receives a complete response.
//! Generated files, native actions, and tool receipts are different: replay is
//! unsafe once any of those has escaped the provider.

use anyhow::Result;
use jcode_message_types::StreamEvent;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Whether an event renders as content on the consumer side, such that
/// replaying the request after it was emitted would visibly duplicate output.
///
/// Transient connection labels can be overwritten safely. Usage snapshots,
/// prices, and response attributes instead accumulate within an attempt.
fn stream_event_is_replay_visible(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextDelta(_)
        | StreamEvent::TextSuffixReplace { .. }
        | StreamEvent::TextDone
        | StreamEvent::ToolUseStart { .. }
        | StreamEvent::ToolInputDelta(_)
        | StreamEvent::ToolInputDeltaFor { .. }
        | StreamEvent::ToolUseEndFor { .. }
        | StreamEvent::ToolUseSignatureFor { .. }
        | StreamEvent::ToolUseEnd
        | StreamEvent::ToolUseSignature(_)
        | StreamEvent::ToolResult { .. }
        | StreamEvent::SoftInterruptRelayed { .. }
        | StreamEvent::GeneratedImage { .. }
        | StreamEvent::ThinkingDelta(_)
        | StreamEvent::ThinkingSignatureDelta(_)
        | StreamEvent::OpenAIReasoning { .. }
        | StreamEvent::MessageEnd { .. }
        | StreamEvent::Compaction { .. }
        | StreamEvent::NativeToolCall { .. }
        | StreamEvent::ProviderNative { .. }
        // Attribution must be rolled back even if no text arrived, otherwise
        // an attempt lacking model metadata can inherit the failed model ID.
        | StreamEvent::ResolvedModel { .. }
        | StreamEvent::TokenUsage { .. }
        | StreamEvent::MeteredCost(_)
        | StreamEvent::CacheWriteTtls(_)
        | StreamEvent::ServiceTier { .. } => true,
        StreamEvent::ThinkingStart
        | StreamEvent::ThinkingEnd
        | StreamEvent::ThinkingDone { .. }
        | StreamEvent::RetryRollback { .. }
        | StreamEvent::CacheObservation(_)
        | StreamEvent::InputIncludesCache(_)
        | StreamEvent::ConnectionType { .. }
        | StreamEvent::ConnectionPhase { .. }
        | StreamEvent::StatusDetail { .. }
        | StreamEvent::ServingAccount { .. }
        | StreamEvent::ServingRoute { .. }
        | StreamEvent::Error { .. }
        | StreamEvent::SessionId(_)
        | StreamEvent::UpstreamProvider { .. } => false,
    }
}

/// Provider searches, clock observations and message phases are read-only.
/// Roll them back with draft text. Unknown native actions fail closed.
pub fn stream_event_commits_work(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::GeneratedImage { .. }
        | StreamEvent::NativeToolCall { .. }
        | StreamEvent::ToolResult { .. } => true,
        StreamEvent::ProviderNative { provider, item } => {
            use jcode_message_types::provider_native::{
                OPENAI_MESSAGE_PHASE, is_openai_timing_item,
            };
            match (provider.as_str(), item["type"].as_str()) {
                ("openai", _) if is_openai_timing_item(item) => false,
                ("openai", Some("web_search_call" | OPENAI_MESSAGE_PHASE))
                | ("anthropic", Some("web_search_tool_result"))
                | ("gemini", Some("thought" | "tool_search_call" | "tool_search_result")) => false,
                ("anthropic", Some("server_tool_use")) => item["name"] != "web_search",
                _ => true,
            }
        }
        _ => false,
    }
}

#[derive(Default)]
struct AttemptReport {
    visible: bool,
    committed: bool,
    forwarded_error: bool,
}

/// Dropping the guard aborts the attempt's forwarder. A single task owns the
/// report, so waiting for it also orders all events before any retry decision.
pub struct AttemptGuard {
    forwarder: JoinHandle<AttemptReport>,
}

impl AttemptGuard {
    async fn drain(mut self) -> Result<AttemptReport, tokio::task::JoinError> {
        (&mut self.forwarder).await
    }

    /// Drain a successful attempt. Use [`Self::finish_checked`] on any path that can replay.
    pub async fn finish(self) -> bool {
        match self.drain().await {
            Ok(report) => report.visible,
            Err(error) => {
                jcode_logging::warn(&format!("Provider event forwarding failed: {error}"));
                false
            }
        }
    }

    /// Drain before *any* retry or transport/model fallback. None means stop:
    /// the consumer left, it already got the failure, or we reported a terminal
    /// error here. Some(true) means the draft needs a rollback before replay.
    pub async fn finish_checked(
        self,
        outer: &mpsc::Sender<Result<StreamEvent>>,
        failure: Option<&str>,
    ) -> Option<bool> {
        use crate::recovery::{INFERENCE_NO_REPLAY, turn_stop};
        let terminal = match self.drain().await {
            Err(_) => anyhow::anyhow!("{INFERENCE_NO_REPLAY}: provider event forwarding failed"),
            Ok(report) => {
                if outer.is_closed() || report.forwarded_error {
                    return None;
                }
                match failure {
                    Some(message) if turn_stop(message).is_some() => {
                        anyhow::Error::msg(message.to_owned())
                    }
                    Some(message) if report.committed => {
                        anyhow::anyhow!("{INFERENCE_NO_REPLAY}: {message}")
                    }
                    _ => return Some(report.visible),
                }
            }
        };
        if outer.send(Err(terminal)).await.is_err() {
            jcode_logging::debug("Provider consumer closed before terminal delivery");
        }
        None
    }
}

impl Drop for AttemptGuard {
    fn drop(&mut self) {
        self.forwarder.abort();
    }
}

/// Wrap `outer` for a single retry attempt. Returns a sender to pass into the
/// attempt's `stream_response` call and a guard that reports whether the
/// attempt emitted replay-visible output.
///
/// All events are forwarded in order to `outer`. The forwarder ends when the
/// attempt sender (and all its clones) are dropped, so callers must drop the
/// returned sender (usually implicit: `stream_response` consumes it) before
/// awaiting the guard.
pub fn track_attempt_output(
    outer: mpsc::Sender<Result<StreamEvent>>,
) -> (mpsc::Sender<Result<StreamEvent>>, AttemptGuard) {
    let (attempt_tx, mut attempt_rx) = mpsc::channel::<Result<StreamEvent>>(32);
    let forwarder = tokio::spawn(async move {
        let mut report = AttemptReport::default();
        loop {
            let item = tokio::select! {
                biased;
                _ = outer.closed() => break,
                item = attempt_rx.recv() => match item {
                    Some(item) => item,
                    None => break,
                },
            };
            match &item {
                Err(_) | Ok(StreamEvent::Error { .. }) => report.forwarded_error = true,
                Ok(event) => {
                    report.visible |= stream_event_is_replay_visible(event);
                    report.committed |= stream_event_commits_work(event)
                        || matches!(
                            event,
                            StreamEvent::MessageEnd { .. }
                                | StreamEvent::SoftInterruptRelayed { .. }
                        );
                }
            }
            if outer.send(item).await.is_err() {
                // Consumer hung up; closing the attempt channel lets the
                // in-flight attempt observe `tx.closed()` / send errors.
                break;
            }
        }
        report
    });
    (attempt_tx, AttemptGuard { forwarder })
}

/// Only race cancellable work against consumer closure. A credential rotation
/// already in flight must finish persistence before entering this boundary.
pub async fn while_consumer_open<T>(
    outer: &mpsc::Sender<Result<StreamEvent>>,
    operation: impl std::future::Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = outer.closed() => None,
        result = operation => Some(result),
    }
}

/// Backoff belongs to the request. Stop must not leave a sleeping retry
/// task that opens a new connection after its consumer has gone away.
pub async fn wait_to_retry(
    outer: &mpsc::Sender<Result<StreamEvent>>,
    delay: std::time::Duration,
) -> bool {
    while_consumer_open(outer, tokio::time::sleep(delay))
        .await
        .is_some()
        && !outer.is_closed()
}

/// Exponential backoff with +/-20% jitter for provider retry loops.
///
/// Pure exponential backoff retries every in-flight session in lockstep during
/// a correlated upstream outage (thundering herd). Jitter spreads the retries
/// out. `attempt` is the 0-based index of the attempt about to run (so the
/// first retry, `attempt == 1`, waits ~`base_ms`).
pub fn retry_backoff_delay(attempt: u32, base_ms: u64) -> std::time::Duration {
    use rand::Rng;
    let exp = base_ms.saturating_mul(1u64 << attempt.saturating_sub(1).min(16));
    let jittered = (exp as f64 * rand::rng().random_range(0.8..1.2)) as u64;
    std::time::Duration::from_millis(jittered.max(1))
}

#[cfg(test)]
mod tests;
