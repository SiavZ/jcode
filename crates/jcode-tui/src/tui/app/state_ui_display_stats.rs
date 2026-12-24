// Purpose: Publish prompt image previews and maintain transcript statistics and image signatures.
// Invariants: Deduplicate previews, invalidate image changes and keep incremental edits consistent with full scans.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// └── crates/jcode-tui/src/tui/app/terminal_title.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/collaboration.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
use super::*;

impl App {
    /// Publish attachments immediately, without waiting for a history refresh.
    /// The user prompt must already have been echoed into the transcript.
    pub(in crate::tui::app) fn publish_user_image_previews(&mut self, images: &[(String, String)]) {
        let Some(ordinal) = self
            .display_messages
            .iter()
            .filter(|message| {
                message.effective_role() == "user"
                    && !crate::session::is_attached_image_label_text(&message.content)
            })
            .count()
            .checked_sub(1)
        else {
            return;
        };
        let anchor = Some(crate::session::RenderedImageAnchor::UserPrompt { ordinal });
        let previews = images
            .iter()
            .filter(|(media_type, data)| {
                media_type.starts_with("image/")
                    && !data.is_empty()
                    && !self.remote_side_pane_images.iter().any(|existing| {
                        existing.anchor == anchor
                            && existing.media_type == *media_type
                            && existing.data == *data
                    })
            })
            .map(|(media_type, data)| crate::session::RenderedImage {
                media_type: media_type.clone(),
                data: data.clone(),
                label: None,
                source: crate::session::RenderedImageSource::UserInput,
                anchor: anchor.clone(),
                history_message_index: None,
            })
            .collect();
        self.append_live_inline_images(previews);
    }

    pub(super) fn recompute_display_message_stats(&mut self) {
        self.display_edit_line_counts = self.display_messages.iter().fold((0, 0), |counts, msg| {
            let (added, removed) = super::super::terminal_title::edit_line_counts(msg);
            (counts.0 + added, counts.1 + removed)
        });
        self.display_user_message_count = self
            .display_messages
            .iter()
            .filter(|message| message.effective_role() == "user")
            .count();
        self.display_edit_tool_message_count = self
            .display_messages
            .iter()
            .filter(|message| Self::display_message_is_edit_tool(message))
            .count();
    }

    /// Whether a single display message counts as an edit-tool message for the
    /// incrementally-maintained `display_edit_tool_message_count`.
    pub(super) fn display_message_is_edit_tool(message: &DisplayMessage) -> bool {
        message
            .tool_data
            .as_ref()
            .map(|tool| tools_ui::is_edit_tool_name(&tool.name))
            .unwrap_or(false)
    }

    /// Fold a single message into the cached display-message counters with the
    /// given sign (+1 when added, -1 when removed). This keeps the counters
    /// O(1) per mutation instead of rescanning the whole transcript via
    /// `recompute_display_message_stats`, which made appending M messages one at
    /// a time cumulatively O(M^2).
    pub(in crate::tui::app) fn adjust_display_message_stats(
        &mut self,
        message: &DisplayMessage,
        added: bool,
    ) {
        let counts = super::super::terminal_title::edit_line_counts(message);
        let update = |total: usize, count: usize| {
            if added {
                total.saturating_add(count)
            } else {
                total.saturating_sub(count)
            }
        };
        self.display_edit_line_counts = (
            update(self.display_edit_line_counts.0, counts.0),
            update(self.display_edit_line_counts.1, counts.1),
        );
        let delta: isize = if added { 1 } else { -1 };
        if message.effective_role() == "user" {
            self.display_user_message_count =
                (self.display_user_message_count as isize + delta).max(0) as usize;
        }
        if Self::display_message_is_edit_tool(message) {
            self.display_edit_tool_message_count =
                (self.display_edit_tool_message_count as isize + delta).max(0) as usize;
        }
    }
}

impl App {
    pub(in crate::tui::app) fn append_live_inline_images(
        &mut self,
        images: Vec<crate::session::RenderedImage>,
    ) -> bool {
        if images.is_empty() {
            return false;
        }
        self.remote_side_pane_images.extend(images);
        self.invalidate_side_pane_images_signature();
        self.update_pinned_images_auto_hide();
        true
    }

    /// Drop the cached inline-image signature so the next prepared frame
    /// recomputes it. Needed when the image set changes without a
    /// display-messages mutation (e.g. a live SidePaneImages event).
    pub(in crate::tui::app) fn invalidate_side_pane_images_signature(&mut self) {
        self.side_pane_images_signature_cache.set(None);
    }

    /// Drop rendered inline images and every cache keyed by their contents.
    /// Use this when the entire transcript is discarded.
    pub(crate) fn clear_inline_image_state(&mut self) {
        self.remote_side_pane_images.clear();
        self.invalidate_side_pane_images_signature();
        self.expanded_images.clear();
        self.expanded_images_version = self.expanded_images_version.wrapping_add(1);
    }
}
