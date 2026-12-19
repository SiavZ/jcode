// Purpose: Define the multi-click counter and composer selection anchor that App stores as fields.
// Invariants: Clicks count as one sequence only within the multi-click window and on the same cell.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_selection/state.rs
// └── external: std [runtime]
use std::time::{Duration, Instant};

/// Two presses closer together than this (and on the same or an adjacent cell)
/// count as a multi-click. Crossterm reports no click count, so we derive it.
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(400);

/// Derives single/double/triple clicks from raw mouse-down events.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClickCounter {
    last: Option<(Instant, u16, u16, u8)>,
}

impl ClickCounter {
    /// Record a left press at `(column, row)` and return its click count
    /// (1 = single, 2 = double, 3 = triple). A fourth rapid click starts over.
    pub(crate) fn register(&mut self, now: Instant, column: u16, row: u16) -> u8 {
        let count = match self.last {
            Some((at, last_col, last_row, count))
                if count < 3
                    && now.saturating_duration_since(at) <= MULTI_CLICK_WINDOW
                    && last_col.abs_diff(column) <= 1
                    && last_row.abs_diff(row) <= 1 =>
            {
                count + 1
            }
            _ => 1,
        };
        self.last = Some((now, column, row, count));
        count
    }

    pub(crate) fn reset(&mut self) {
        self.last = None;
    }
}

/// Anchor end of the composer selection, bound to the exact draft it was made
/// on. Many paths replace `App::input` wholesale (history recall, transcripts,
/// reload/prompt restore, submit, queued-message edit, slash commands); rather
/// than trusting each of them to drop the anchor, the selection validates
/// itself: once the draft text differs from the one the anchor was taken on,
/// the selection is gone and can never delete unrelated text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputSelectionAnchor {
    pub(super) byte: usize,
    pub(super) draft: u64,
}
