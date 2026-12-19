// Purpose: Hold partial tool JSON and thought signatures until completion, interruption or rollback.
// Invariants: Keep each call's input separate and refresh normalized intent when draining pending calls.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// └── crates/jcode-message-types/src/blocks.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/keyed_tool_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/network.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/stream_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// └── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// Purpose: Track raw JSON for each in-flight streaming tool call.
use super::*;

/// Keep raw JSON separate for every in-flight call. Unkeyed providers address
/// the most recently started call, preserving the legacy sequential behavior.
#[derive(Default)]
pub(super) struct PendingStreamingTools {
    pub(super) calls: Vec<(ToolCall, String)>,
}

impl PendingStreamingTools {
    pub(super) fn start(&mut self, tool: ToolCall) {
        self.calls.push((tool, String::new()));
    }

    pub(super) fn signature(&mut self, id: &str, signature: &str) {
        if let Some((tool, _)) = self.calls.iter_mut().find(|(tool, _)| tool.id == id) {
            tool.thought_signature = Some(signature.to_owned());
        }
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = ToolCall> + '_ {
        self.calls.drain(..).map(|(mut tool, input)| {
            tool.input = ToolCall::parse_streamed_input_to_object(&input);
            tool.refresh_intent_from_input();
            tool
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.calls.clear();
    }
}
