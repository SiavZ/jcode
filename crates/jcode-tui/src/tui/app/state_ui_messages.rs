// Purpose: Convert stored messages, apply row mutations and coalesce repeated notices.
// Invariants: Maintain prompt history and version counters while excluding task lifecycle rows from chat.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_overnight.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tool_durations.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reminder_tests.rs
// └── crates/jcode-tui/src/tui/app/state_ui_storage.rs
use crate::tui::reload_notice::reload_notice_rank;
#[path = "state_ui_messages_tool_durations.rs"]
mod tool_durations;
use tool_durations::carry_over_tool_durations;

use super::state_ui_history_marker::parse_compacted_history_marker;
#[path = "state_ui_messages_compacted_history.rs"]
mod compacted_history;

use super::state_ui_storage::{
    compact_display_message_tool_data, compact_display_messages_for_storage,
};
use super::*;
#[cfg(test)]
#[path = "state_ui_reminder_tests.rs"]
mod reminder_tests;

#[path = "state_ui_messages_clear.rs"]
mod clear;
#[path = "state_ui_messages_overnight.rs"]
mod overnight;
#[path = "state_ui_messages_paging.rs"]
mod paging;
#[path = "state_ui_messages_tasks.rs"]
mod tasks;
fn display_message_from_stored_message(
    message: &crate::session::StoredMessage,
) -> Option<DisplayMessage> {
    let text = stored_message_visible_text(message);
    if text.trim().is_empty() {
        return None;
    }
    if matches!(message.role, Role::User) && is_background_task_lifecycle_message(&text) {
        return Some(DisplayMessage::background_task(text));
    }
    if !matches!(message.role, Role::Assistant)
        && let Some(swarm) = super::remote_notifications::swarm_delivery_display_message(&text)
    {
        return Some(swarm);
    }
    match message.display_role {
        Some(crate::session::StoredDisplayRole::JarvisUser) => {
            Some(DisplayMessage::jarvis_user(text))
        }
        Some(crate::session::StoredDisplayRole::FileActivity) => {
            super::remote_notifications::typed_file_activity_display_message(&text)
                .or_else(|| Some(DisplayMessage::system(text)))
        }
        Some(crate::session::StoredDisplayRole::System) => {
            let shown = crate::todo::auto_poke_display_summary(&text)
                .map(str::to_owned)
                .unwrap_or(text);
            Some(DisplayMessage::system(shown))
        }
        Some(crate::session::StoredDisplayRole::BackgroundTask) => {
            Some(DisplayMessage::background_task(text))
        }
        None => match message.role {
            Role::User => {
                if crate::session::is_scheduled_task_message(message) {
                    return Some(DisplayMessage::system(text));
                }
                // Synthetic auto-poke continuations are persisted as user
                // turns for the model but must not display as user prompts.
                if crate::todo::is_auto_poke_message(&text) {
                    // Gate continuations are written for the model; the user
                    // only needs to know the check happened.
                    match crate::todo::auto_poke_display_summary(&text) {
                        Some(summary) => Some(DisplayMessage::system(summary.to_string())),
                        None => Some(DisplayMessage::system(text)),
                    }
                } else {
                    Some(DisplayMessage::user(text))
                }
            }
            Role::Assistant => Some(DisplayMessage::assistant(text)),
        },
    }
}

fn is_background_task_lifecycle_message(content: &str) -> bool {
    let content = content.trim_start();
    content.starts_with("**Background task**")
        || content.starts_with("**Background task started**")
        || content.starts_with("**Background task progress**")
        || content.starts_with("**Background task stalled**")
}

/// A tool row for a provider-executed tool (hosted web search), which streams
/// mid-response as part of the current attempt rather than after it.
pub(super) fn is_attempt_provider_native_row(message: &DisplayMessage) -> bool {
    message.role == "tool"
        && message.tool_data.as_ref().is_some_and(|tool| {
            crate::message::provider_native::is_provider_native_tool_id(&tool.id)
        })
}

fn stored_message_visible_text(message: &crate::session::StoredMessage) -> String {
    let mut parts = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text, .. }
            | ContentBlock::Reasoning { text }
            | ContentBlock::ReasoningTrace { text } => {
                if !text.trim().is_empty() {
                    parts.push(text.trim().to_string());
                }
            }
            ContentBlock::AnthropicThinking { .. } | ContentBlock::OpenAIReasoning { .. } => {}
            ContentBlock::ToolUse { name, input, .. } => {
                parts.push(format!("[tool:{} {}]", name, input));
            }
            ContentBlock::ToolResult { content, .. } => {
                if !content.trim().is_empty() {
                    parts.push(content.trim().to_string());
                }
            }
            ContentBlock::Image { media_type, .. } => {
                parts.push(format!("[image:{}]", media_type));
            }
            ContentBlock::Video { media_type, .. } => {
                parts.push(format!("[video:{media_type}]"));
            }
            ContentBlock::OpenAICompaction { .. }
            | ContentBlock::ToolReference { .. }
            | ContentBlock::ProviderNative { .. } => {}
        }
    }
    parts.join("\n\n")
}

impl App {
    /// Keep overload and effort downgrade notices in chat, while transport details
    /// remain transient. Check the current turn to deduplicate replayed notices
    /// even after another detail has replaced the status label.
    pub(super) fn apply_status_detail(&mut self, detail: String) {
        let mut notices = [
            "OpenAI reported server overload",
            "Persistent unavailable:",
            crate::message::video::PREVIEW,
        ]
        .into_iter();
        if let Some(prefix) = notices.find(|prefix| detail.starts_with(prefix))
            && !self
                .display_messages
                .iter()
                .rev()
                .take_while(|message| message.role != "user")
                .any(|message| message.role == "system" && message.content.starts_with(prefix))
        {
            self.push_display_message(DisplayMessage::system(detail.clone()));
        }
        self.status_detail = Some(detail);
    }

    pub fn push_display_message(&mut self, message: DisplayMessage) {
        self.push_display_message_with_prompt_import(message, true);
    }

    pub(super) fn push_display_message_with_prompt_import(
        &mut self,
        mut message: DisplayMessage,
        import_prompt: bool,
    ) {
        message.normalize_jarvis_role();
        if is_background_task_lifecycle_message(&message.content) {
            if matches!(message.role.as_str(), "user" | "system") {
                message.role = "background_task".to_string();
            } else if message.role != "background_task" && message.role != "assistant" {
                return;
            }
        }
        if message.role == "tool" && message.duration_secs.is_none() {
            message.duration_secs = DisplayMessage::tool_duration_from_output(&message.content);
        }
        compact_display_message_tool_data(&mut message);
        if import_prompt && message.role == "user" {
            self.import_prompt_history(&message.content);
        }
        // Keep Ctrl+L's spacer as a clear boundary when new content arrives.
        // The renderer packs only the content after it while following the tail,
        // so sending a prompt does not restore the pre-clear conversation.
        if self.try_collapse_reload_notice(&message) {
            return;
        }
        if self.try_coalesce_repeated_display_message(&message) {
            return;
        }
        let is_tool = message.role == "tool";
        // Track the trailing run of assistant messages so a provider
        // RetryRollback can remove exactly the current attempt's committed
        // output. Any non-assistant message (user/tool/system) is a fence: it
        // proves earlier assistant messages belong to completed work.
        // Provider-native tool rows (hosted web search) are emitted mid-stream
        // by the same attempt, so they count as attempt output, not a fence.
        if message.role == "assistant" {
            self.last_response_at = Some(std::time::SystemTime::now());
        }
        if message.role == "assistant" || is_attempt_provider_native_row(&message) {
            self.attempt_committed_assistant_messages += 1;
        } else {
            self.attempt_committed_assistant_messages = 0;
        }
        // Maintain the cached display-message counters incrementally for this
        // single append, then bump the version without a full O(M) rescan.
        // Appending is the hot path; rescanning every append was O(M^2) over a
        // long session.
        self.adjust_display_message_stats(&message, true);
        self.display_messages.push(message);
        self.bump_display_messages_version_no_stats();
        if is_tool && self.diff_mode.has_side_pane() && self.diff_pane_auto_scroll {
            self.diff_pane_scroll = usize::MAX;
        }
    }

    pub(super) fn replace_display_messages(&mut self, mut messages: Vec<DisplayMessage>) {
        self.capture_visible_prompt_history();
        messages.retain_mut(|message| {
            message.normalize_jarvis_role();
            if !is_background_task_lifecycle_message(&message.content) {
                return true;
            }
            if matches!(message.role.as_str(), "user" | "system") {
                message.role = "background_task".to_string();
            }
            matches!(message.role.as_str(), "background_task" | "assistant")
        });
        for message in &mut messages {
            if message.role == "tool" && message.duration_secs.is_none() {
                message.duration_secs = DisplayMessage::tool_duration_from_output(&message.content);
            }
        }
        compact_display_messages_for_storage(&mut messages);
        self.display_messages = messages;
        self.adopt_prompt_history_display();
        self.attempt_committed_assistant_messages = 0;
        self.sync_compacted_history_lazy_from_display_messages();
        self.bump_display_messages_version();
        self.note_runtime_memory_event_force("display_messages_replaced", "display_history_reset");
    }

    pub(super) fn replace_display_message_content(&mut self, idx: usize, content: String) -> bool {
        if let Some(message) = self.display_messages.get_mut(idx) {
            if message.content != content {
                message.content = content;
                self.bump_display_messages_version();
            }
            true
        } else {
            false
        }
    }

    pub(super) fn replace_display_message_title_and_content(
        &mut self,
        idx: usize,
        title: Option<String>,
        content: String,
    ) -> bool {
        if let Some(message) = self.display_messages.get_mut(idx) {
            if message.title != title || message.content != content {
                message.title = title;
                message.content = content;
                self.bump_display_messages_version();
            }
            true
        } else {
            false
        }
    }

    pub(super) fn set_latest_tool_duration(&mut self, tool_call_id: &str, seconds: f32) {
        if let Some(message) = self.display_messages.iter_mut().rev().find(|message| {
            message
                .tool_data
                .as_ref()
                .is_some_and(|tool| tool.id == tool_call_id)
        }) {
            message.duration_secs = Some(seconds);
            self.bump_display_messages_version();
        }
    }

    pub(super) fn replace_latest_tool_display_message(
        &mut self,
        tool_call_id: &str,
        title: Option<String>,
        content: String,
    ) -> bool {
        let Some(idx) = self.display_messages.iter().rposition(|message| {
            message.tool_data.as_ref().map(|tool| tool.id.as_str()) == Some(tool_call_id)
        }) else {
            return false;
        };

        // A tool moved to the background finishes its foreground card with the
        // background lifecycle notification returned by the tool. The same
        // notification also drives the retained row in the pinned status band,
        // so remove the transient tool card instead of turning it into a second
        // transcript representation.
        if is_background_task_lifecycle_message(&content) {
            self.remove_display_message(idx);
            return true;
        }

        self.replace_display_message_title_and_content(idx, title, content)
    }

    /// Move a live status message (such as a progress checklist) to the end of
    /// the transcript so it stays next to the composer while later output
    /// arrives. Returns the message's new index.
    pub(super) fn move_display_message_to_end(&mut self, idx: usize) -> usize {
        let last = self.display_messages.len().saturating_sub(1);
        if idx >= last {
            return idx;
        }
        let message = self.display_messages.remove(idx);
        self.display_messages.push(message);
        self.bump_display_messages_version();
        last
    }

    pub(super) fn remove_display_message(&mut self, idx: usize) -> Option<DisplayMessage> {
        if idx < self.display_messages.len() {
            let removed = self.display_messages.remove(idx);
            self.bump_display_messages_version();
            Some(removed)
        } else {
            None
        }
    }

    pub(super) fn append_reload_message(&mut self, line: &str) {
        if let Some(idx) = self
            .display_messages
            .iter()
            .rposition(Self::is_reload_message)
        {
            let msg = &mut self.display_messages[idx];
            if !msg.content.is_empty() {
                msg.content.push('\n');
            }
            msg.content.push_str(line);
            msg.title = Some("Reload".to_string());
            self.bump_display_messages_version();
        } else {
            self.push_display_message(
                DisplayMessage::system(line.to_string()).with_title("Reload"),
            );
        }
    }

    pub(super) fn is_client_maintenance_message(message: &DisplayMessage, title: &str) -> bool {
        message.role == "system" && message.title.as_deref() == Some(title)
    }

    pub(super) fn is_reload_message(message: &DisplayMessage) -> bool {
        message.role == "system"
            && message
                .title
                .as_deref()
                .is_some_and(|title| title == "Reload" || title.starts_with("Reload: "))
    }

    /// Reconnect/reload produces several back-to-back status notices
    /// ("Reconnected successfully", "Reload complete - continuing",
    /// "Server reloaded; resuming interrupted work"). Keep only one line:
    /// drop a redundant later notice, or replace a plain UI notice with the
    /// more informative resume directive. Returns true if `message` was handled.
    fn try_collapse_reload_notice(&mut self, message: &DisplayMessage) -> bool {
        let Some(new_rank) = reload_notice_rank(message) else {
            return false;
        };
        let Some(last) = self.display_messages.last() else {
            return false;
        };
        let Some(last_rank) = reload_notice_rank(last) else {
            return false;
        };
        if new_rank <= last_rank {
            return true;
        }
        if last_rank == 1 {
            // Plain UI-only notice: swap it for the resume directive.
            self.display_messages.pop();
            self.bump_display_messages_version();
        }
        false
    }

    fn try_coalesce_repeated_display_message(&mut self, message: &DisplayMessage) -> bool {
        if !Self::is_repeat_compactable_display_message(message) {
            return false;
        }

        let Some(last) = self.display_messages.last_mut() else {
            return false;
        };
        if !Self::is_repeat_compactable_display_message(last) {
            return false;
        }

        let (last_base, last_count) = Self::split_repeat_suffix(&last.content);
        if last.role != message.role
            || last.title != message.title
            || last.tool_calls != message.tool_calls
            || last.duration_secs != message.duration_secs
            || last_base != message.content
        {
            return false;
        }

        let next_count = last_count.saturating_add(1);
        last.content = Self::format_repeated_display_content(message.content.as_str(), next_count);
        self.bump_display_messages_version();
        true
    }

    fn is_repeat_compactable_display_message(message: &DisplayMessage) -> bool {
        matches!(message.role.as_str(), "system" | "error")
            && message.title.is_none()
            && message.tool_calls.is_empty()
            && message.tool_data.is_none()
            && message.duration_secs.is_none()
            && !message.content.contains(['\n', '\r'])
    }

    fn split_repeat_suffix(content: &str) -> (&str, u32) {
        const REPEAT_PREFIX: &str = " [×";

        let Some(prefix_idx) = content.rfind(REPEAT_PREFIX) else {
            return (content, 1);
        };
        if !content.ends_with(']') {
            return (content, 1);
        }

        let digits = &content[prefix_idx + REPEAT_PREFIX.len()..content.len() - 1];
        if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
            return (content, 1);
        }

        match digits.parse::<u32>() {
            Ok(count) if count >= 2 => (&content[..prefix_idx], count),
            _ => (content, 1),
        }
    }

    fn format_repeated_display_content(content: &str, repeat_count: u32) -> String {
        if repeat_count <= 1 {
            content.to_string()
        } else {
            format!("{content} [×{repeat_count}]")
        }
    }
}

include!("state_ui_messages_helpers_01.rs");
