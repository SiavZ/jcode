// Purpose: Decide whether a completed Claude Code input write may be rearmed.
// Invariants: Started is irreversible. Only matching queue evidence with a clean drain proves non-delivery.
use super::*;

/// Inputs of one turn.
pub struct TurnRequest<'a> {
    pub admission: Option<&'a mut jcode_provider_core::InputAdmission>,
    pub child: &'a Arc<ChildHandle>,
    /// `None` adopts a turn Claude Code started on its own instead of prompting.
    pub user_line: Option<Value>,
    pub turn_uuid: String,
    pub tools: &'a [ToolDefinition],
    pub approval: TurnApproval,
    pub login_hint: String,
    /// Account name in usage-limit errors, e.g. `Claude Code (claude-hiq)`.
    pub account: String,
    /// Limits this child last reported: a repeated rejection names no reset.
    pub known_limits: Option<ClaudeCodeRateLimits>,
    pub out: &'a mpsc::Sender<Result<StreamEvent>>,
    pub results: &'a mut mpsc::Receiver<NativeToolResult>,
    /// Messages the user sends mid-turn; the CLI reads them at a tool boundary.
    pub steer_queue: Option<jcode_agent_runtime::SoftInterruptQueue>,
    pub on_rate_limits: &'a (dyn Fn(ClaudeCodeRateLimits) + Send + Sync),
    /// What this reply already shows from a child that died.
    pub(crate) shown: NativeHistory,
}

#[derive(Default)]
pub(super) struct Lifecycle {
    pub(super) not_written: bool,
    pub(super) started: bool,
    queued: bool,
}

impl Lifecycle {
    pub(super) fn observe(&mut self, line: &serde_json::Value) -> bool {
        if line["state"] == "queued" {
            self.queued = true;
        } else {
            self.started = true;
        }
        self.queued && !self.started
    }

    pub(super) fn unread(&self, child: &ChildHandle, end: &TurnEnd) -> bool {
        !self.started
            && (self.not_written
                || self.queued
                    && matches!(end, TurnEnd::Exited(_))
                    && child.drained.load(std::sync::atomic::Ordering::Acquire))
    }
}

/// A usage-limit rejection may be retried only before our own response.
/// A started prompt on a dead process has no such rejection receipt.
pub(super) fn settle(
    input: Option<&mut jcode_provider_core::InputAdmission>,
    end: &TurnEnd,
    unread: bool,
    rejected_without_output: bool,
) -> anyhow::Result<()> {
    if let Some(input) = input
        && (unread || matches!(end, TurnEnd::Finished | TurnEnd::RateLimited))
    {
        let rearm = unread || *end == TurnEnd::RateLimited && rejected_without_output;
        jcode_base::session::claude_input::transition(input, false, rearm)?;
    }
    Ok(())
}

pub(crate) async fn emit_all(
    out: &mpsc::Sender<Result<StreamEvent>>,
    events: Vec<StreamEvent>,
    native_history: &mut NativeHistory,
) -> bool {
    for event in events {
        native_history.observe(&event);
        if out.send(Ok(event)).await.is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[test]
fn a_late_queue_event_never_undoes_a_possible_start() {
    for state in ["started", "completed", "unknown", ""] {
        let mut lifecycle = Lifecycle::default();
        assert!(lifecycle.observe(&serde_json::json!({"state": "queued"})));
        assert!(!lifecycle.observe(&serde_json::json!({"state": state})));
        assert!(!lifecycle.observe(&serde_json::json!({"state": "queued"})));
    }
}
