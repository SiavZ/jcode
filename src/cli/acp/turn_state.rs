//! Purpose: Accumulate ACP turn usage and derive terminal stop reasons.
//! Invariants: Usage snapshots are deduplicated per call and cancellation wins over other terminal outcomes.
//! Outbound module/file tree:
//! src/cli/acp/turn_state.rs
//! ├── src/cli/acp.rs
//! └── external: serde_json [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/turn_state.rs
//! └── src/cli/acp.rs
use super::*;
// TurnUsage lives in usage.rs (upstream 470d6bbb33).
#[derive(Debug, Default, Clone)]
pub(super) struct TurnOutcome {
    /// Usage before the ack belongs to an earlier turn (prompt_execution).
    pub(super) acked: bool,
    /// A turn started after the ack: ours, unless another client's tag names it.
    pub(super) started: bool,
    interrupted: bool,
    terminal: Option<&'static str>,
}
impl TurnOutcome {
    pub(super) fn observe(&mut self, event: &ServerEvent, prompt_id: u64) {
        match event {
            ServerEvent::Ack { id } if *id == prompt_id => self.acked = true,
            ServerEvent::TurnStarted { .. } if self.acked => self.started = true,
            ServerEvent::Interrupted if self.acked => self.interrupted = true,
            ServerEvent::KvCacheRequest { .. } | ServerEvent::RetryRollback { .. } => {
                self.terminal = None
            }
            ServerEvent::TurnStopped {
                reason,
                message,
                provider_stop_reason,
            } => match reason {
                crate::protocol::TurnStopReason::LimitReached => {
                    let raw = provider_stop_reason.as_deref().unwrap_or("");
                    let lower = message.to_ascii_lowercase();
                    self.terminal = Some(
                        if raw.contains("turn_requests")
                            || lower.contains("request limit")
                            || lower.contains("max turn")
                        {
                            "max_turn_requests"
                        } else {
                            "max_tokens"
                        },
                    );
                }
                crate::protocol::TurnStopReason::ProviderGuardrail => {
                    self.terminal = Some("refusal")
                }
                crate::protocol::TurnStopReason::Interrupted if self.acked => {
                    self.interrupted = true
                }
                _ => {}
            },
            ServerEvent::ProviderGuardrail { stop_reason, .. } => {
                if stop_reason.as_deref().is_some_and(is_refusal) {
                    self.terminal = Some("refusal");
                }
            }
            _ => {}
        }
    }
    pub(super) fn stop_reason(&self, cancelled: bool) -> &'static str {
        if cancelled || self.interrupted {
            "cancelled"
        } else {
            self.terminal.unwrap_or("end_turn")
        }
    }
}
fn is_refusal(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    [
        "refusal",
        "content_filter",
        "safety",
        "blocked",
        "prohibited",
        "guardrail",
    ]
    .iter()
    .any(|v| reason.contains(v))
}
pub(super) fn prompt_response(stop: &str, usage: &TurnUsage) -> Value {
    let mut value = json!({"stopReason":stop});
    if let Some(usage) = usage.to_acp() {
        value["usage"] = usage;
    }
    value
}

/// A shared agent lock timeout carries a retry hint, just like a provider limit.
pub(super) fn daemon_busy(message: &str) -> bool {
    matches!(
        message,
        "Already processing a message"
            | "Cannot handle message while the session is busy. Try again after the current turn finishes."
    )
}
