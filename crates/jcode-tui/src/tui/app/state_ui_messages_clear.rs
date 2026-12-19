// Purpose: Support terminal-style clear, transcript removal and context-preserving clear.
// Invariants: Avoid stacking spacers and preserve provider context and queued drafts on view-only clear.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/ui.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn clear_display_messages(&mut self) {
        self.capture_visible_prompt_history();
        self.compacted_history_lazy = CompactedHistoryLazyState::default();
        // The transcript is about to be discarded; forget where the live reasoning
        // block started so a stale offset can't slice the new stream.
        self.reasoning_block_start = None;
        self.turn_reasoning_traces.clear();
        self.last_response_at = None;
        if !self.display_messages.is_empty() {
            self.display_messages.clear();
            self.bump_display_messages_version();
        }
        self.adopt_prompt_history_display();
    }

    /// Terminal-style clear (Ctrl+L): append a viewport-height blank spacer
    /// and snap to the bottom, so the screen shows a clean prompt while the
    /// whole transcript stays one scroll-up away, exactly like a terminal's
    /// clear-with-scrollback. Nothing is deleted; context, queue, and draft
    /// are untouched. Contrast with `/cls` (`clear_view_keep_context`), which
    /// actually wipes the rendered transcript.
    pub(in crate::tui::app) fn clear_view_terminal_style(&mut self) {
        let rows = crate::tui::ui::last_chat_viewport_height();
        // Pressing Ctrl+L repeatedly (or on an already-empty screen) should
        // not stack blank pages: with a trailing spacer and nothing after it,
        // the viewport is already visually clear, so just re-snap.
        let already_clear = self
            .display_messages
            .last()
            .is_some_and(|message| message.role == "spacer");
        if rows > 0 && !already_clear && !self.display_messages.is_empty() {
            self.push_display_message(DisplayMessage::spacer(rows));
        }
        self.follow_chat_bottom();
    }

    /// View-only clear (`/cls`): wipe the rendered transcript while
    /// keeping provider context, queued messages, and the input draft intact,
    /// so the model still remembers everything. Contrast with `/clear`
    /// (`reset_current_session`), which discards context too, and Ctrl+L,
    /// which merely snaps to the bottom of the chat.
    pub(in crate::tui::app) fn clear_view_keep_context(&mut self) {
        self.clear_display_messages();
        // The rendered transcript is gone, so every entry in the
        // process-global ACTIVE_DIAGRAMS registry is orphaned (same rationale
        // as reset_current_session; partial-retention paths like /rewind must
        // NOT do this).
        crate::tui::mermaid::clear_active_diagrams();
        self.scroll_offset = 0;
        self.auto_scroll_paused = false;
        self.set_status_notice("View cleared (context kept)");
    }
}
