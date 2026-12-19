// Purpose: Convert shared session rows to display messages with restored timing and voice roles.
// Invariants: Only tool rows receive timing and explicit milliseconds take precedence over a parsed output header.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/jarvis.rs
// └── crates/jcode-tui-messages/src/message.rs
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/message/tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/native.rs
use super::DisplayMessage;
use jcode_session_types::RenderedMessage;

impl DisplayMessage {
    /// Convert the shared session renderer output into the TUI transcript model.
    pub fn from_rendered_message(item: RenderedMessage) -> Self {
        let duration_secs = (item.role == "tool")
            .then(|| {
                item.tool_duration_ms
                    .map(|ms| ms as f32 / 1000.0)
                    .or_else(|| Self::tool_duration_from_output(&item.content))
            })
            .flatten();
        let mut row = Self {
            role: item.role,
            content: item.content,
            tool_calls: item.tool_calls,
            duration_secs,
            title: None,
            tool_data: item.tool_data,
        };
        row.normalize_jarvis_role();
        row
    }
}

pub fn display_messages_from_rendered_messages(
    messages: impl IntoIterator<Item = RenderedMessage>,
) -> Vec<DisplayMessage> {
    messages
        .into_iter()
        .map(DisplayMessage::from_rendered_message)
        .collect()
}
