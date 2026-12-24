// Purpose: Estimate scroll limits and move or resume tail following in the transcript.
// Invariants: Clamp to available history and report whether scrolling actually changed the offset.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/widgets.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/compacted_windows.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// └── crates/jcode-tui/src/tui/app/tui_state.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn scroll_max_estimate(&self) -> usize {
        let renderer_max = crate::tui::ui::last_max_scroll();
        let Some(layout) = crate::tui::ui::last_layout_snapshot() else {
            return renderer_max.max(
                self.display_messages
                    .len()
                    .saturating_mul(100)
                    .saturating_add(self.streaming.streaming_text.len()),
            );
        };

        // In the steady state the renderer has already computed the exact scroll
        // extent from the prepared/cached transcript. Avoid re-walking and
        // measuring every message on each scroll input, which is noticeable in
        // very long sessions. The estimate below is only needed while streaming
        // can make LAST_MAX_SCROLL stale between frames.
        if renderer_max > 0 && !self.is_processing && self.streaming.streaming_text.is_empty() {
            return renderer_max;
        }

        // While streaming, input can arrive after new text has been appended but before the next
        // full frame recomputes LAST_MAX_SCROLL.  Using only the stale rendered max makes the first
        // scroll-up convert from bottom-follow mode to an absolute offset that is too close to the
        // top, so the viewport appears to jump/shift as the transcript grows.  Keep the renderer's
        // exact value when available, but never let the estimate fall behind the current transcript.
        let width = layout.messages_area.width.max(1) as usize;
        let viewport = layout.messages_area.height as usize;
        let estimated_lines = self.estimated_chat_wrapped_lines(width);
        let estimated_max = estimated_lines.saturating_sub(viewport);
        renderer_max.max(estimated_max)
    }

    fn estimated_chat_wrapped_lines(&self, width: usize) -> usize {
        use unicode_width::UnicodeWidthStr;

        fn wrapped_text_lines(text: &str, width: usize) -> usize {
            if text.is_empty() {
                return 0;
            }
            text.lines()
                .map(|line| UnicodeWidthStr::width(line).max(1).div_ceil(width))
                .sum::<usize>()
                .max(1)
        }

        // Summing wrapped lines across the whole transcript on every scroll input
        // is O(messages) and noticeable on long sessions while streaming (when the
        // renderer's exact LAST_MAX_SCROLL can be momentarily stale). The history
        // portion only changes when `display_messages_version` changes, so memoize
        // it per (version, width) and add only the live streaming delta each call.
        thread_local! {
            static MESSAGE_LINES_CACHE: std::cell::Cell<Option<(u64, usize, usize)>> =
                const { std::cell::Cell::new(None) };
        }

        let message_lines = MESSAGE_LINES_CACHE.with(|cache| {
            if let Some((version, cached_width, lines)) = cache.get()
                && version == self.display_messages_version
                && cached_width == width
            {
                return lines;
            }
            let lines = self
                .display_messages
                .iter()
                .map(|message| wrapped_text_lines(&message.content, width))
                .sum::<usize>();
            cache.set(Some((self.display_messages_version, width, lines)));
            lines
        });

        message_lines.saturating_add(wrapped_text_lines(&self.streaming.streaming_text, width))
    }

    /// Scroll the chat transcript up by `amount` lines.
    ///
    /// Returns `true` if the stored scroll position actually changed. Callers
    /// (e.g. the mouse-wheel queue) rely on this to avoid accumulating
    /// "phantom" scroll once the viewport is already pinned to the top.
    pub(in crate::tui::app) fn scroll_up(&mut self, amount: usize) -> bool {
        // A user scroll supersedes a pending resize anchor.
        self.pending_resize_anchor = None;
        // Leaving the collapsed terminal-clear screen: drop the trailing Ctrl+L
        // spacer so scrolling up reveals the transcript immediately instead of
        // first having to travel back through a viewport of blank rows.
        if self.terminal_clear_collapsed() {
            self.display_messages.pop();
            self.bump_display_messages_version();
            self.request_full_repaint();
        }
        // While older compacted history is still settling on screen, the renderer
        // is anchored to a distance-from-bottom rather than `scroll_offset`. Keep
        // scrolling continuous by moving the anchor itself instead of a stale
        // offset the renderer is currently ignoring.
        if let Some(mut anchor) = self.pending_history_anchor {
            let total = crate::tui::ui::last_total_wrapped_lines();
            anchor.lines_from_bottom = anchor
                .lines_from_bottom
                .saturating_add(amount)
                .min(total.max(anchor.lines_from_bottom));
            self.pending_history_anchor = Some(anchor);
            self.auto_scroll_paused = true;
            self.maybe_queue_compacted_history_load();
            // Force a full repaint: ratatui's diff does not re-emit the trailing
            // cell after a wide grapheme (emoji/CJK) when the symbol is unchanged,
            // so terminals like kitty/foot leave a stale "ghost" char from the
            // previous frame. See ratatui issue #2357. Buffer invalidation re-emits
            // every cell without the ED2 clear escape that made images flicker
            // during scroll (issue #404).
            self.request_full_repaint();
            return true;
        }
        let before = (self.scroll_offset, self.auto_scroll_paused);
        let max = self.scroll_max_estimate();
        if !self.auto_scroll_paused {
            let rendered_max = crate::tui::ui::last_max_scroll();
            let current_abs = max.saturating_sub(self.scroll_offset);
            self.scroll_offset = current_abs.saturating_sub(amount);
            if rendered_max > 0 {
                self.scroll_offset = self.scroll_offset.min(rendered_max.saturating_sub(amount));
            }
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub(amount);
        }
        self.auto_scroll_paused = true;
        // If the upward scroll bottomed out against the top of the currently
        // loaded content, fold the unsatisfied intent into the prefetch as
        // overshoot so the newly loaded history scrolls into view smoothly.
        let overshoot = if self.scroll_offset == 0 { amount } else { 0 };
        self.maybe_queue_compacted_history_load_with_overshoot(overshoot);
        let changed = before != (self.scroll_offset, self.auto_scroll_paused);
        if changed {
            // See note above (ratatui #2357): force a clean repaint on scroll so
            // wide-grapheme trailing cells cannot leave a ghost character.
            self.request_full_repaint();
        }
        changed
    }

    pub(in crate::tui::app) fn pause_chat_auto_scroll(&mut self) {
        // A user scroll supersedes a pending resize anchor.
        self.pending_resize_anchor = None;
        if self.auto_scroll_paused {
            return;
        }

        let max = self.scroll_max_estimate();

        self.scroll_offset = max.saturating_sub(self.scroll_offset.min(max));
        self.auto_scroll_paused = true;
    }

    /// Scroll the chat transcript down by `amount` lines.
    ///
    /// Returns `true` if the stored scroll position actually changed. When the
    /// view is already following the bottom this is a no-op and returns
    /// `false`, so the mouse-wheel queue does not accumulate phantom scroll
    /// that would later have to be undone before scrolling up moves the view.
    pub(in crate::tui::app) fn scroll_down(&mut self, amount: usize) -> bool {
        // A user scroll supersedes a pending resize anchor.
        self.pending_resize_anchor = None;
        // Mirror `scroll_up`: while an older-history prepend is still settling,
        // the renderer is anchored to distance-from-bottom, so move the anchor
        // toward the bottom instead of a stale `scroll_offset`.
        if let Some(mut anchor) = self.pending_history_anchor {
            if anchor.lines_from_bottom == 0 {
                return false;
            }
            anchor.lines_from_bottom = anchor.lines_from_bottom.saturating_sub(amount);
            self.pending_history_anchor = Some(anchor);
            // ratatui #2357: clean repaint on scroll to avoid wide-grapheme ghosts.
            self.request_full_repaint();
            return true;
        }
        if !self.auto_scroll_paused {
            // Already pinned to the bottom: nothing further to scroll.
            return false;
        }
        let before = self.scroll_offset;
        let max = self.scroll_max_estimate();
        let rendered_max = crate::tui::ui::last_max_scroll();
        // The renderer's exact extent is the authoritative ceiling. Only fall
        // back to the (possibly inflated) estimate while streaming can leave
        // `rendered_max` stale at 0 even though there is content to scroll.
        let bottom_threshold = if rendered_max > 0 {
            rendered_max.min(max)
        } else if self.is_processing || !self.streaming.streaming_text.is_empty() {
            max
        } else {
            // Not streaming and nothing to scroll: we are already at the bottom.
            0
        };
        self.scroll_offset = self.scroll_offset.saturating_add(amount);
        let changed = if self.scroll_offset >= bottom_threshold {
            self.follow_chat_bottom();
            true
        } else {
            // Never let the stored offset grow past the largest offset that
            // still moves the rendered viewport. Otherwise scrolling down at
            // (or near) the bottom silently accumulates "phantom" offset that
            // later has to be undone before scrolling up moves the view again.
            self.scroll_offset = self.scroll_offset.min(bottom_threshold);
            self.scroll_offset != before
        };
        if changed {
            // ratatui #2357: clean repaint on scroll to avoid wide-grapheme ghosts.
            self.request_full_repaint();
        }
        changed
    }

    pub(in crate::tui::app) fn follow_chat_bottom(&mut self) {
        self.pending_history_anchor = None;
        // Resuming the tail drops any reading position captured for a resize.
        self.pending_resize_anchor = None;
        self.scroll_offset = 0;
        self.auto_scroll_paused = false;
        crate::tui::ui::request_tail_follow_snap();
    }

    /// Whether the view is in the terminal-style cleared state: the transcript
    /// ends in a Ctrl+L spacer, the viewport is pinned to the bottom, and no
    /// new output has arrived since. In that state every visible transcript row
    /// is blank, so the renderer collapses the messages area and the numbered
    /// prompt sits at the top of the screen like a terminal after `clear`.
    /// Any new message, stream, or scroll-up immediately ends it.
    pub(crate) fn terminal_clear_collapsed(&self) -> bool {
        !self.auto_scroll_paused
            && self.pending_history_anchor.is_none()
            && !self.is_processing
            && self.streaming.streaming_text.is_empty()
            && self
                .display_messages
                .last()
                .is_some_and(|message| message.role == "spacer")
    }

    pub(in crate::tui::app) fn debug_scroll_up(&mut self, amount: usize) {
        self.scroll_up(amount);
    }

    pub(in crate::tui::app) fn debug_scroll_down(&mut self, amount: usize) {
        self.scroll_down(amount);
    }

    pub(in crate::tui::app) fn debug_scroll_top(&mut self) {
        self.scroll_offset = 0;
        self.auto_scroll_paused = true;
    }

    pub(in crate::tui::app) fn debug_scroll_bottom(&mut self) {
        self.follow_chat_bottom();
    }
}
