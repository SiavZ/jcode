// Purpose: Track text, tool use and stopping conditions independently of the streaming buffer.
// Invariants: Require a normal text-only finish and preserve an earlier reply across a quiet wake.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/response_output.rs
// ├── crates/jcode-base/src/message.rs
// └── crates/jcode-base/src/util.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/response_output.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
/// Output of the current provider response, independent of the render buffer.
/// Compaction may commit that buffer before the turn's Done event arrives.
#[derive(Clone, Debug, Default)]
pub(super) struct ResponseOutput {
    has_text: bool,
    has_tools: bool,
    ended_normally: bool,
    no_reply: bool,
    finished: bool,
    /// Only model output since the last usage report. Never persisted or
    /// included in provider counters, cache diagnostics, or the spend ledger.
    pub(super) unreported_bytes: usize,
    pub(super) output_price: Option<f32>,
    /// Inline usage preview. Remote snapshots live in `CostState` instead.
    pub(super) pending_cost: f32,
    /// Gateway context and output estimate for an in-progress dashboard
    /// snapshot. Not an input to settlement, compaction or cache diagnostics.
    pub(super) replay_preview: Option<(Option<u64>, Option<u64>)>,
}

impl ResponseOutput {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn estimated_output_cost(&self) -> f32 {
        let tokens = self.unreported_bytes / crate::util::APPROX_CHARS_PER_TOKEN;
        self.output_price
            .map_or(0.0, |price| tokens as f32 * price / 1_000_000.0)
    }

    pub(super) fn text(&mut self, text: &str) {
        self.has_text |= !text.trim().is_empty();
    }

    pub(super) fn replace_text(&mut self, text: &str) {
        self.has_text = !text.trim().is_empty();
    }

    pub(super) fn tool(&mut self) {
        self.has_tools = true;
    }

    pub(super) fn finish(&mut self, stop_reason: Option<&str>) {
        self.unreported_bytes = 0;
        let no_reply = stop_reason == Some(crate::message::NO_REPLY_STOP_REASON);
        // A quiet wake drained after a real reply keeps that reply's ending.
        if no_reply && self.finished && !self.no_reply {
            return;
        }
        self.finished = true;
        self.no_reply = no_reply;
        // Unknown, truncated, tool-use, and guardrail endings are not evidence
        // that a final answer was delivered. None is normal for some providers.
        self.ended_normally = matches!(
            stop_reason,
            None | Some("end_turn" | "stop" | "stop_sequence" | "completed")
        );
    }

    /// The turn was a deliberate empty reply and did no work.
    pub(super) fn no_reply(&self) -> bool {
        self.no_reply
    }

    pub(super) fn has_final_response(&self) -> bool {
        self.has_completed_text() && !self.has_tools
    }

    // A single serverless response can include both tool progress and the final answer.
    pub(super) fn has_completed_text(&self) -> bool {
        self.has_text && self.ended_normally
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_response_requires_text_without_tools_and_a_normal_end() {
        for reason in [None, Some("end_turn"), Some("stop"), Some("completed")] {
            let mut output = ResponseOutput::default();
            output.text(" \n");
            output.finish(reason);
            assert!(!output.has_final_response());
            output.text("Done.");
            assert!(output.has_final_response());
            output.tool();
            assert!(output.has_completed_text());
            assert!(!output.has_final_response());
            output.text("Commentary after a tool call");
            assert!(!output.has_final_response());
            output.reset();
            assert!(!output.has_final_response());
        }
        for reason in [
            "max_tokens",
            "length",
            "refusal",
            "tool_use",
            "pause_turn",
            "unknown",
        ] {
            let mut output = ResponseOutput::default();
            output.text("Partial answer");
            output.finish(Some(reason));
            assert!(!output.has_final_response(), "{reason}");
        }
    }

    #[test]
    fn replacement_can_remove_an_answer() {
        let mut output = ResponseOutput::default();
        output.text("Tool markup, not an answer");
        output.finish(None);
        output.replace_text("");
        assert!(!output.has_final_response());
    }
}
