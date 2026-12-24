// Purpose: Describe available space, resident positions and the visible and retained results of placement.
// Invariants: Track an absolute content row for each anchor. Missing reliable widths fall back to the current side profile.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// └── crates/jcode-tui/src/tui/info_widget_selection.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_settle.rs
// ├── crates/jcode-tui/src/tui/info_widget_settle_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/transcript_pane.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/widget_pass.rs
// ├── crates/jcode-tui/src/tui/ui_debug_capture.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout/badge_margins.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/badges.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/chrome.rs
// └── crates/jcode-tui/src/tui/ui_viewport/visible_transcript.rs
use crate::tui::info_widget::WidgetPlacement;

/// Persistent memory of where a widget lives, so it can hold a fixed screen slot
/// across frames (HUD-style) instead of being re-solved from scratch each frame.
#[derive(Debug, Clone)]
pub(crate) struct WidgetAnchor {
    pub placement: WidgetPlacement,
    /// Consecutive frames this anchor has been retained but not rendered.
    pub hidden_frames: u16,
    /// Absolute transcript line the widget's top row is pinned to. Residents
    /// always ride with this content line, so they stick to the same pocket of
    /// negative space and scroll along with the text. When the view is pinned at
    /// the bottom and new lines append, the resident drifts up with its content.
    pub content_top: usize,
}

/// Result of a placement pass: what to render now, plus the anchor memory to feed
/// back in next frame.
pub(crate) struct PlacementOutcome {
    pub visible: Vec<WidgetPlacement>,
    pub anchors: Vec<WidgetAnchor>,
}

/// Margin information for layout calculation.
#[derive(Debug, Clone, Default)]
pub struct Margins {
    /// Free widths on the right side for each row.
    pub right_widths: Vec<u16>,
    /// Free widths on the left side for each row (only populated in centered mode).
    pub left_widths: Vec<u16>,
    /// Whether we're in centered mode.
    pub centered: bool,
    /// Look-ahead "reliable" free widths: per row, the width that stays free across
    /// a small band of upcoming/recent scroll lines. When non-empty these gate where
    /// *new* widgets may dock (Phase 2) so a freshly placed widget won't be covered
    /// by a long line a frame later. Pinned widgets (Phase 1) still size themselves
    /// to the instantaneous `right_widths`/`left_widths` for full coverage. Empty =
    /// fall back to the instantaneous widths (no look-ahead).
    pub right_reliable: Vec<u16>,
    pub left_reliable: Vec<u16>,
    /// Absolute transcript line shown on the first visible row this frame. Lets the
    /// placement engine translate a content-anchored widget by the scroll delta so
    /// it rides the transcript instead of holding a fixed screen row.
    pub scroll_top: usize,
    /// Rows at the top of the area that are synthetic chrome (pinned todos,
    /// previous-prompt preview) rather than transcript. A widget that sticks to
    /// the top edge sticks just below them, not on top of them.
    pub content_start_row: usize,
    /// The transcript under the widgets is still changing this frame (a turn is
    /// streaming or a scroll animation is in flight). A resident widget whose
    /// slot got covered waits that churn out in place; once content has settled
    /// a covered slot is permanent and the widget re-homes immediately.
    pub content_churning: bool,
}

impl Margins {
    /// Reliable right-side widths for dock gating, falling back to instantaneous.
    pub(super) fn right_dock_widths(&self) -> &[u16] {
        if self.right_reliable.is_empty() {
            &self.right_widths
        } else {
            &self.right_reliable
        }
    }
    /// Reliable left-side widths for dock gating, falling back to instantaneous.
    pub(super) fn left_dock_widths(&self) -> &[u16] {
        if self.left_reliable.is_empty() {
            &self.left_widths
        } else {
            &self.left_reliable
        }
    }
}
