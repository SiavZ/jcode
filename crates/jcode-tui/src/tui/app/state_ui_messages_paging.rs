// Purpose: Capture resize and paging anchors and request older conversation windows.
// Invariants: Reject stale generations or missing visible tails and retry without discarding the anchor.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── crates/jcode-tui/src/tui/ui_viewport/prompt_preview.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/compacted_windows.rs
// └── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
use super::*;

const COMPACTED_HISTORY_CHUNK_MESSAGES: usize = 64;
const COMPACTED_HISTORY_LOAD_SCROLL_THRESHOLD: usize = 2;
impl App {
    /// Number of wrapped lines from the top of the chat viewport that should be
    /// treated as the "near the top" zone that proactively loads older history.
    /// Prefetching roughly one viewport ahead means scrolling up keeps flowing
    /// instead of stalling at a hard wall and then jumping.
    fn compacted_history_prefetch_threshold(&self) -> usize {
        let viewport = crate::tui::ui::last_layout_snapshot()
            .map(|layout| layout.messages_area.height as usize)
            .unwrap_or(0);
        // Trigger when within ~one viewport of the top, with a small floor so the
        // behavior is sensible even before the first layout snapshot exists.
        viewport.max(COMPACTED_HISTORY_LOAD_SCROLL_THRESHOLD)
    }

    /// Capture a viewport anchor describing the reader's current distance from
    /// the bottom of the transcript, plus any leftover upward scroll intent that
    /// could not be satisfied because the view was already at the top of the
    /// currently-loaded content. The next render that includes the newly loaded
    /// (prepended) history resolves this back into an absolute `scroll_offset`,
    /// keeping the content under the reader stable across the load.
    pub(in crate::tui::app) fn capture_history_anchor(&mut self, overshoot: usize) {
        // Don't clobber an anchor that is still waiting to be resolved; the
        // original distance-from-bottom remains correct across further prepends.
        if self.pending_history_anchor.is_some() {
            return;
        }
        let total = crate::tui::ui::last_total_wrapped_lines();
        if total == 0 {
            return;
        }
        // The top of the viewport currently sits at absolute line `scroll_offset`
        // within the pre-prepend transcript (length `total`). Its distance from
        // the bottom is invariant when older lines are prepended, so capture it
        // (plus any unsatisfied upward intent as `overshoot`) and let the next
        // render map it back to an absolute offset against the larger total.
        let scroll = self.scroll_offset.min(total);
        let lines_from_bottom = total.saturating_sub(scroll).saturating_add(overshoot);
        // A prepend shifts content ordinals, so a resize anchor captured against
        // the pre-prepend frame can no longer be trusted to name the same
        // message. Drop it; this prepend anchor is authoritative.
        self.pending_resize_anchor = None;
        self.pending_history_anchor = Some(super::super::HistoryScrollAnchor {
            lines_from_bottom,
            base_total: total,
        });
    }

    /// Adopt a resolved history anchor once a frame containing the newly loaded
    /// content has rendered. Returns true when the scroll position changed.
    pub(in crate::tui::app) fn reconcile_history_anchor(&mut self) -> bool {
        let Some(anchor) = self.pending_history_anchor else {
            return false;
        };
        let total = crate::tui::ui::last_total_wrapped_lines();
        // Wait until a frame with the prepended content has actually rendered
        // (its total wrapped-line count differs from the captured base).
        if total == 0 || total == anchor.base_total {
            return false;
        }
        let resolved = crate::tui::ui::last_resolved_chat_scroll();
        self.pending_history_anchor = None;
        let changed = self.scroll_offset != resolved || !self.auto_scroll_paused;
        self.scroll_offset = resolved;
        self.auto_scroll_paused = true;
        changed
    }

    /// Capture the reader's position in content coordinates before a resize
    /// rewraps the transcript. Only meaningful while parked in history; while
    /// following the tail the resize snaps to the new bottom instead.
    pub(in crate::tui::app) fn capture_resize_anchor(&mut self) {
        if !self.auto_scroll_paused {
            return;
        }
        // A prepend anchor may be pending here, and this capture is still the
        // right one: a content position is width-independent, while the prepend
        // anchor's row distance is only meaningful at the width it was captured
        // at. So this anchor takes precedence while it exists, and the prepend
        // anchor adopts the resolved row afterwards. The prepend anchor still
        // wins when it is captured *after* this one (see
        // `capture_history_anchor`), which is what stops a prepended duplicate
        // from being misnamed.
        //
        // ponytail: if the prepended history is still in flight (a remote load)
        // and contains a message identical to the anchored one, this ordinal can
        // name the older copy until messages get a stable identity.
        let Some(frame) = crate::tui::ui::last_chat_frame() else {
            return;
        };
        // The row actually on screen, not the stored index (which may exceed
        // the scrollable range after an earlier widen).
        let row = crate::tui::ui::last_resolved_chat_scroll();
        let Some(target) = jcode_tui_messages::content_pos_at_row(&frame, row) else {
            return;
        };
        let captured_width = crate::tui::ui::last_layout_snapshot()
            .map(|layout| layout.messages_area.width)
            .unwrap_or(0);
        self.pending_resize_anchor = Some(super::super::PendingResizeAnchor {
            target,
            captured_width,
            captured_scroll: row,
        });
    }

    /// Adopt the row the renderer resolved from a pending resize anchor, once a
    /// frame laid out against the new geometry has rendered. Returns true when
    /// the scroll position changed.
    pub(in crate::tui::app) fn reconcile_resize_anchor(&mut self) -> bool {
        let Some(pending) = self.pending_resize_anchor else {
            return false;
        };
        let width = crate::tui::ui::last_layout_snapshot()
            .map(|layout| layout.messages_area.width)
            .unwrap_or(0);
        let resolved = crate::tui::ui::last_resolved_chat_scroll();
        // Wait until a frame has been laid out against the new geometry: either
        // the viewport width moved off the captured one, or the resolved row
        // already differs from the row captured. Both readings are stale until
        // that frame exists, so resolving early would adopt the old position.
        if width == pending.captured_width && resolved == pending.captured_scroll {
            return false;
        }
        self.pending_resize_anchor = None;
        let changed = self.scroll_offset != resolved;
        self.scroll_offset = resolved;
        self.auto_scroll_paused = true;
        changed
    }

    pub(in crate::tui::app) fn maybe_queue_compacted_history_load(&mut self) {
        self.maybe_queue_compacted_history_load_with_overshoot(0);
    }

    pub(in crate::tui::app) fn maybe_queue_compacted_history_load_with_overshoot(
        &mut self,
        overshoot: usize,
    ) {
        if self.recent_history_paging.request.is_some() {
            return;
        }
        if !self.auto_scroll_paused {
            return;
        }
        if self.scroll_offset > self.compacted_history_prefetch_threshold() {
            return;
        }
        if self.compacted_history_lazy.remaining_messages == 0 {
            return;
        }
        if self
            .compacted_history_lazy
            .pending_request_visible
            .is_some()
        {
            return;
        }
        // Throttle to one chunk per settled frame: while an anchor is still
        // waiting to resolve on screen, hold off so prepends never compound into
        // a visible jump.
        if self.pending_history_anchor.is_some() {
            return;
        }

        let next_visible = self
            .compacted_history_lazy
            .visible_messages
            .saturating_add(COMPACTED_HISTORY_CHUNK_MESSAGES)
            .min(self.compacted_history_lazy.total_messages);
        if next_visible <= self.compacted_history_lazy.visible_messages {
            return;
        }

        // Anchor the viewport before mutating so the prepend stays seamless.
        self.capture_history_anchor(overshoot);

        if self.is_remote {
            self.compacted_history_lazy.pending_request_visible = Some(next_visible);
            self.set_status_notice(format!(
                "Loading older history… {} of {}",
                next_visible, self.compacted_history_lazy.total_messages
            ));
        } else {
            self.apply_local_compacted_history_window(next_visible);
        }
    }

    /// The expanded prompt history (Alt+E) lists the last few prompts above
    /// the viewport. A lazily loaded transcript may hold only one or two of
    /// them, which makes the toggle look dead, so pull older history in until
    /// the list is full. Returns true when a load was started.
    pub(in crate::tui::app) fn maybe_backfill_expanded_prompt_history(&mut self) -> bool {
        const MAX_LOADS_PER_TOGGLE: u8 = 8;
        if !crate::tui::ui::viewport::prompt_history_expanded()
            || self.compacted_history_lazy.remaining_messages == 0
            || self
                .compacted_history_lazy
                .pending_request_visible
                .is_some()
            || self.recent_history_paging.request.is_some()
            || self.pending_history_anchor.is_some()
            || self.prompt_history_backfill.1 >= MAX_LOADS_PER_TOGGLE
        {
            return false;
        }
        // Wait for a frame that includes the previous load before asking again.
        let total = crate::tui::ui::last_total_wrapped_lines();
        if self.prompt_history_backfill.0 == Some(total) {
            return false;
        }
        let scroll = crate::tui::ui::last_resolved_chat_scroll();
        let offscreen_prompts = crate::tui::ui::last_chat_frame().map_or(0, |frame| {
            frame
                .wrapped_user_prompt_starts
                .partition_point(|line| *line < scroll)
        });
        if offscreen_prompts >= crate::tui::ui::viewport::EXPANDED_PROMPT_PREVIEW_COUNT {
            return false;
        }
        let next_visible = self
            .compacted_history_lazy
            .visible_messages
            .saturating_add(COMPACTED_HISTORY_CHUNK_MESSAGES)
            .min(self.compacted_history_lazy.total_messages);
        if next_visible <= self.compacted_history_lazy.visible_messages {
            return false;
        }
        self.prompt_history_backfill = (Some(total), self.prompt_history_backfill.1 + 1);
        if self.auto_scroll_paused {
            self.capture_history_anchor(0);
        }
        if self.is_remote {
            self.compacted_history_lazy.pending_request_visible = Some(next_visible);
        } else {
            self.apply_local_compacted_history_window(next_visible);
        }
        true
    }

    pub(in crate::tui::app) fn take_pending_compacted_history_load(&mut self) -> Option<usize> {
        if self
            .recent_history_paging
            .retry_at
            .is_some_and(|deadline| Instant::now() < deadline)
        {
            return None;
        }
        self.recent_history_paging.retry_at = None;
        self.compacted_history_lazy.pending_request_visible.take()
    }

    /// A response computed before a live append or rewind must not discard it.
    /// Retry against the new generation while retaining the viewport anchor.
    pub(in crate::tui::app) fn accept_recent_history_response(&mut self, id: u64) -> bool {
        let Some((expected, version, visible)) = self.recent_history_paging.request else {
            return !self.recent_history_window_active();
        };
        if id != expected {
            return false;
        }
        self.recent_history_paging.request = None;
        if version != self.display_messages_version {
            if self.recent_history_window_active() {
                self.restore_pending_compacted_history_load(visible);
                self.recent_history_paging.retry_at =
                    Some(Instant::now() + Duration::from_millis(250));
            }
            return false;
        }
        true
    }

    pub(in crate::tui::app) fn recent_history_page_contains_visible_tail(
        &mut self,
        messages: &mut [DisplayMessage],
        visible: usize,
    ) -> bool {
        if !self.recent_history_window_active() {
            return true;
        }
        compact_display_messages_for_storage(messages);
        // A busy agent may supply a persisted snapshot. Generation fencing
        // alone cannot detect a snapshot already stale when we sent the request.
        // Require its real transcript tail to include the rows on screen, while
        // ignoring local status notices which are never part of server history.
        let meaningful = |role: &str| matches!(role, "user" | "assistant" | "tool");
        let current: Vec<_> = self
            .display_messages
            .iter()
            .filter(|m| meaningful(&m.role))
            .collect();
        let incoming: Vec<_> = messages.iter().filter(|m| meaningful(&m.role)).collect();
        let matches = current.is_empty()
            || incoming.windows(current.len()).any(|window| {
                window
                    .iter()
                    .zip(&current)
                    .all(|(new, old)| new.role == old.role && new.content == old.content)
            });
        if !matches {
            self.restore_pending_compacted_history_load(visible);
            self.recent_history_paging.retry_at = Some(Instant::now() + Duration::from_millis(250));
        }
        matches
    }

    /// Whether there are older compacted-history messages not yet loaded into the
    /// display transcript.
    pub(in crate::tui::app) fn compacted_history_has_remaining(&self) -> bool {
        self.compacted_history_lazy.remaining_messages > 0
    }

    pub(in crate::tui::app) fn restore_pending_compacted_history_load(
        &mut self,
        visible_messages: usize,
    ) {
        self.compacted_history_lazy.pending_request_visible = Some(visible_messages);
    }

    #[cfg(test)]
    pub(in crate::tui::app) fn compacted_history_lazy_state(&self) -> &CompactedHistoryLazyState {
        &self.compacted_history_lazy
    }
}
