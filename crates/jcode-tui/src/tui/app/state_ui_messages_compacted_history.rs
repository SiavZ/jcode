// Purpose: Install an older transcript window and recover hidden prompt metadata.
// Invariants: Preserve viewport anchors and prefer authoritative prompt counts over local reconstruction.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_history_marker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tool_durations.rs
// └── crates/jcode-tui/src/tui/app/state_ui_storage.rs
//! Compacted display-history replacement.

use super::*;

impl App {
    pub(in super::super) fn apply_compacted_history_window(
        &mut self,
        mut messages: Vec<DisplayMessage>,
        images: Vec<crate::session::RenderedImage>,
        total_messages: usize,
        visible_messages: usize,
        remaining_messages: usize,
        hidden_user_prompts: usize,
    ) {
        let recent_history = self.recent_history_window_active();
        // A load that arrives while the reader follows the tail (the Alt+E
        // prompt-history backfill) must not pull them up to the old history.
        let following_tail = !self.auto_scroll_paused && self.pending_history_anchor.is_none();
        compact_display_messages_for_storage(&mut messages);
        carry_over_tool_durations(&self.display_messages, &mut messages);
        self.display_messages = messages;
        self.remote_side_pane_images = images;
        self.invalidate_side_pane_images_signature();
        self.compacted_history_lazy = CompactedHistoryLazyState {
            total_messages,
            visible_messages,
            remaining_messages,
            hidden_user_prompts,
            pending_request_visible: None,
        };
        if recent_history {
            // Once the current transcript is fully visible, its original
            // compaction marker (if any) becomes the next lazy history source.
            self.sync_compacted_history_lazy_from_display_messages();
        }
        self.auto_scroll_paused = true;
        // Older messages are prepended above the current view. If the reader had
        // an anchor captured (they scrolled up to trigger this load), leave the
        // scroll position for the next render to resolve so the content under
        // them stays put instead of teleporting to the new absolute top. Only
        // fall back to the top when there is no anchor to honor.
        if self.pending_history_anchor.is_none() {
            self.scroll_offset = 0;
        }
        if following_tail {
            self.auto_scroll_paused = false;
        }
        self.bump_display_messages_version();
        self.note_runtime_memory_event_force(
            "compacted_history_loaded",
            "display_history_lazy_window",
        );
        if remaining_messages > 0 {
            self.set_status_notice(format!(
                "Loaded {} compacted messages · {} older hidden",
                visible_messages, remaining_messages
            ));
        } else if total_messages > 0 {
            self.set_status_notice(format!("Loaded all {} compacted messages", total_messages));
        }
    }
}

impl App {
    pub(in crate::tui::app) fn recent_history_window_active(&self) -> bool {
        self.display_messages.first().is_some_and(|message| {
            message.role == "system"
                && message
                    .content
                    .starts_with(crate::protocol::RECENT_HISTORY_MARKER_PREFIX)
        })
    }

    pub(super) fn sync_compacted_history_lazy_from_display_messages(&mut self) {
        let mut lazy = self
            .display_messages
            .first()
            .and_then(parse_compacted_history_marker)
            .unwrap_or_default();
        let marker_hidden_prompts = self
            .display_messages
            .first()
            .filter(|message| parse_compacted_history_marker(message).is_some())
            .and_then(|message| {
                message
                    .content
                    .rsplit_once(" Hidden user prompts: ")
                    .and_then(|(_, count)| count.strip_suffix('.'))
                    .and_then(|count| match count.parse::<usize>() {
                        Ok(count) => Some(count),
                        Err(error) => {
                            crate::logging::warn(&format!(
                                "Invalid compacted-history hidden prompt count: {error}"
                            ));
                            None
                        }
                    })
            });
        // New servers include the authoritative offset. A remote startup stub
        // has no transcript, and a retained local snapshot may be stale.
        // Derive it locally only for legacy markers without that metadata.
        if let Some(hidden) = marker_hidden_prompts {
            lazy.hidden_user_prompts = hidden;
        } else if lazy.remaining_messages > 0 || lazy.total_messages > 0 {
            let visible = if lazy.remaining_messages == 0 {
                usize::MAX
            } else {
                lazy.visible_messages
            };
            let (_, _, compacted_info) =
                crate::session::render_messages_and_images_with_compacted_history(
                    &self.session,
                    visible,
                );
            if let Some(info) = compacted_info {
                lazy.hidden_user_prompts = info.hidden_user_prompts;
            }
        }
        self.compacted_history_lazy = lazy;
    }
}
