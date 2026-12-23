// Purpose: Resolve the scroll offset, including history anchors and the catch-up slide at the tail.
// Invariants: The result never exceeds the maximum scroll, and a requested snap skips the slide.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/tail_scroll.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── crates/jcode-tui/src/tui/ui/render_metrics.rs
use super::*;

/// Appended-row jump size (in rows) above which the tail-follow viewport slides
/// to the bottom over several frames instead of snapping. Small appends
/// (paced streaming) snap as before; only block insertions animate.
const TAIL_CATCHUP_MIN_JUMP: usize = 4;

/// Maximum rows the tail-follow viewport advances per rendered frame while
/// catching up. At animation cadence (~30-60fps) even a full-screen insertion
/// settles within a few hundred milliseconds.
pub(super) const TAIL_CATCHUP_MAX_STEP: usize = 3;

/// Resolve the scroll position while following the live tail. Normally this is
/// just `max_scroll`, but when a large block lands at once (committed message,
/// tool result) the bottom-anchored viewport would teleport everything upward
/// in a single frame - the "big pop". Instead, advance from the previous
/// frame's resolved position by a bounded step so the new content slides into
/// view. Disabled on tiers without decorative animations.
pub(super) fn resolve_tail_follow_scroll(max_scroll: usize, viewport_height: usize) -> usize {
    if super::take_tail_follow_snap_request() {
        super::set_tail_catchup_active(false);
        return max_scroll;
    }
    if !crate::perf::tui_policy().enable_decorative_animations {
        super::set_tail_catchup_active(false);
        return max_scroll;
    }
    let prev = super::last_resolved_chat_scroll();
    // Only animate forward catch-up from an established position. Backward
    // motion (content shrank) and first frames snap directly.
    if prev == 0 || max_scroll <= prev {
        super::set_tail_catchup_active(false);
        return max_scroll;
    }
    let jump = max_scroll - prev;
    // Never let the live tail drift more than a viewport behind (e.g. a huge
    // paste); cap the lag so the catch-up is at most one screen.
    let max_lag = viewport_height.max(TAIL_CATCHUP_MIN_JUMP);
    if jump <= TAIL_CATCHUP_MIN_JUMP {
        super::set_tail_catchup_active(false);
        return max_scroll;
    }
    let floor = max_scroll.saturating_sub(max_lag);
    let next = prev.max(floor).saturating_add(TAIL_CATCHUP_MAX_STEP);
    if next >= max_scroll {
        super::set_tail_catchup_active(false);
        max_scroll
    } else {
        super::set_tail_catchup_active(true);
        next
    }
}

/// Scroll offset for this frame: a pending reading-position anchor first, then
/// the paused offset, then tail following.
pub(super) fn resolve_viewport_scroll(
    app: &dyn TuiState,
    prepared: &PreparedChatFrame,
    max_scroll: usize,
    total_lines: usize,
    viewport_height: usize,
    clear_start: Option<usize>,
) -> usize {
    // When older compacted history is being loaded in, the app hands us the
    // reader's distance-from-bottom instead of an absolute offset. Distance from
    // the bottom is invariant under a top-side prepend, so resolving it against
    // the *current* total keeps the same content under the reader and the load
    // is seamless (no jump to the new absolute top).
    let anchored_scroll = app
        .pending_history_anchor_lines_from_bottom()
        .map(|lines_from_bottom| {
            total_lines
                .saturating_sub(lines_from_bottom)
                .min(max_scroll)
        });
    // A resize rewrapped the transcript while the reader was parked in history.
    // The captured position is in content coordinates, so resolving it against
    // this frame's geometry keeps the same message under the reader instead of
    // reinterpreting a stale line index (issue #1412, persistent half).
    let resize_anchor_scroll = if app.auto_scroll_paused() {
        app.pending_resize_anchor()
            .and_then(|pos| jcode_tui_messages::resolve_content_pos(&pos, prepared, max_scroll))
    } else {
        // The anchor describes a reading position; following the tail is not one.
        None
    };
    let user_scroll = app.scroll_offset().min(max_scroll);
    if let Some(anchored) = resize_anchor_scroll {
        super::set_tail_catchup_active(false);
        anchored
    } else if let Some(anchored) = anchored_scroll {
        super::set_tail_catchup_active(false);
        anchored
    } else if app.auto_scroll_paused() {
        super::set_tail_catchup_active(false);
        user_scroll.min(max_scroll)
    } else {
        // A clear is an explicit viewport boundary, not a jump to animate
        // through old history. Never show rows preceding it while tailing.
        if let Some(start) = clear_start {
            super::set_tail_catchup_active(false);
            max_scroll.max(start)
        } else {
            resolve_tail_follow_scroll(max_scroll, viewport_height)
        }
    }
}
