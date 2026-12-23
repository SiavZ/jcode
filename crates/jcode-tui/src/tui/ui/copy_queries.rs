// Purpose: Turn screen positions into text positions and selections into text, using the recorded snapshots.
// Invariants: Read snapshots only. The automatic scroll zone is one to three rows at each pane edge.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/copy_queries.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// └── crates/jcode-tui/src/tui/ui/display_width.rs
use super::*;

pub(crate) fn copy_point_from_screen(
    column: u16,
    row: u16,
) -> Option<crate::tui::CopySelectionPoint> {
    #[cfg(test)]
    {
        TEST_COPY_VIEWPORT.with(|snapshots| {
            let snapshots = snapshots.borrow().clone();
            snapshots
                .chat
                .as_ref()
                .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
                .or_else(|| {
                    snapshots
                        .side
                        .as_ref()
                        .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
                })
                .or_else(|| {
                    snapshots
                        .input
                        .as_ref()
                        .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
                })
        })
    }
    #[cfg(not(test))]
    {
        let snapshots = copy_viewport_state().lock().ok()?.clone();
        snapshots
            .chat
            .as_ref()
            .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
            .or_else(|| {
                snapshots
                    .side
                    .as_ref()
                    .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
            })
            .or_else(|| {
                snapshots
                    .input
                    .as_ref()
                    .and_then(|snapshot| copy_point_from_snapshot(snapshot, column, row))
            })
    }
}

/// Number of rows at the top/bottom of a pane that act as the browser-style
/// auto-scroll "hot zone". Dragging a selection anywhere inside this band keeps
/// pulling in more transcript, instead of requiring the cursor to land exactly
/// on the boundary row. Scales gently with pane height and is capped so small
/// panes keep a usable middle region.
pub(super) fn edge_autoscroll_zone_rows(height: u16) -> u16 {
    (height / 4).clamp(1, 3)
}

#[cfg(test)]
mod edge_autoscroll_zone_tests {
    use super::edge_autoscroll_zone_rows;

    #[test]
    fn zone_is_at_least_one_row_for_tiny_panes() {
        // Even a 1-2 row pane should keep a usable hot zone so the edge still triggers.
        assert_eq!(edge_autoscroll_zone_rows(0), 1);
        assert_eq!(edge_autoscroll_zone_rows(1), 1);
        assert_eq!(edge_autoscroll_zone_rows(3), 1);
        assert_eq!(edge_autoscroll_zone_rows(4), 1);
    }

    #[test]
    fn zone_scales_with_height_but_is_capped() {
        assert_eq!(edge_autoscroll_zone_rows(8), 2);
        assert_eq!(edge_autoscroll_zone_rows(12), 3);
        // Capped at 3 so tall panes keep a large neutral middle region.
        assert_eq!(edge_autoscroll_zone_rows(40), 3);
        assert_eq!(edge_autoscroll_zone_rows(200), 3);
    }
}

/// Edge point for tick-driven continuous auto-scroll, where there is no live
/// mouse position. Uses the top/bottom boundary row of the pane and its left
/// content column so the selection keeps extending to the freshly revealed line.
pub(crate) fn copy_pane_autoscroll_edge_point(
    pane: crate::tui::CopySelectionPane,
    upward: bool,
) -> Option<crate::tui::CopySelectionPoint> {
    let snapshot = copy_snapshot_for_pane(pane)?;
    let area = snapshot.content_area;
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let edge_row = if upward {
        area.y
    } else {
        area.y.saturating_add(area.height).saturating_sub(1)
    };
    copy_point_from_snapshot(&snapshot, area.x, edge_row)
}

#[cfg(test)]
pub(crate) fn copy_viewport_point_from_screen(
    column: u16,
    row: u16,
) -> Option<crate::tui::CopySelectionPoint> {
    let point = copy_point_from_screen(column, row)?;
    (point.pane == crate::tui::CopySelectionPane::Chat).then_some(point)
}

#[cfg(test)]
pub(crate) fn side_pane_point_from_screen(
    column: u16,
    row: u16,
) -> Option<crate::tui::CopySelectionPoint> {
    let point = copy_point_from_screen(column, row)?;
    (point.pane == crate::tui::CopySelectionPane::SidePane).then_some(point)
}

fn copy_pane_line_text(pane: crate::tui::CopySelectionPane, abs_line: usize) -> Option<String> {
    copy_snapshot_for_pane(pane)?
        .wrapped_plain_line(abs_line)
        .map(str::to_owned)
}

pub(crate) fn copy_viewport_line_text(abs_line: usize) -> Option<String> {
    copy_pane_line_text(crate::tui::CopySelectionPane::Chat, abs_line)
}

pub(crate) fn side_pane_line_text(abs_line: usize) -> Option<String> {
    copy_pane_line_text(crate::tui::CopySelectionPane::SidePane, abs_line)
}

pub(crate) fn input_pane_line_text(abs_line: usize) -> Option<String> {
    copy_pane_line_text(crate::tui::CopySelectionPane::Input, abs_line)
}

fn copy_pane_line_count(pane: crate::tui::CopySelectionPane) -> Option<usize> {
    Some(copy_snapshot_for_pane(pane)?.wrapped_plain_line_count())
}

pub(crate) fn copy_viewport_line_count() -> Option<usize> {
    copy_pane_line_count(crate::tui::CopySelectionPane::Chat)
}

pub(crate) fn side_pane_line_count() -> Option<usize> {
    copy_pane_line_count(crate::tui::CopySelectionPane::SidePane)
}

pub(crate) fn input_pane_line_count() -> Option<usize> {
    copy_pane_line_count(crate::tui::CopySelectionPane::Input)
}

/// Convert a composer (`Input` pane) selection point into a byte offset into
/// `input`, on a char boundary. Uses the last rendered composer snapshot to
/// undo soft wrapping and the prompt prefix, so it is exact for wrapped and
/// multi-line drafts as long as `input` is what was last drawn.
pub(crate) fn input_byte_offset_for_copy_point(
    input: &str,
    point: crate::tui::CopySelectionPoint,
) -> Option<usize> {
    if point.pane != crate::tui::CopySelectionPane::Input {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(crate::tui::CopySelectionPane::Input)?;
    let (raw_line, column) = copy_selection::raw_line_column_from_snapshot(&snapshot, point)?;
    let mut offset = 0usize;
    for (index, line) in input.split('\n').enumerate() {
        if index == raw_line {
            return Some(offset + display_width::display_col_to_byte_offset(line, column));
        }
        offset += line.len() + 1;
    }
    Some(input.len())
}

pub(crate) fn copy_viewport_visible_range() -> Option<(usize, usize)> {
    let snapshot = copy_snapshot_for_pane(crate::tui::CopySelectionPane::Chat)?;
    Some((snapshot.scroll, snapshot.visible_end))
}

#[cfg(test)]
pub(crate) fn side_pane_visible_range() -> Option<(usize, usize)> {
    let snapshot = copy_snapshot_for_pane(crate::tui::CopySelectionPane::SidePane)?;
    Some((snapshot.scroll, snapshot.visible_end))
}

pub(crate) fn copy_pane_first_visible_point(
    pane: crate::tui::CopySelectionPane,
) -> Option<crate::tui::CopySelectionPoint> {
    let snapshot = copy_snapshot_for_pane(pane)?;
    if snapshot.scroll >= snapshot.visible_end
        || snapshot.scroll >= snapshot.wrapped_plain_line_count()
    {
        return None;
    }
    Some(crate::tui::CopySelectionPoint {
        pane,
        abs_line: snapshot.scroll,
        column: 0,
    })
}

pub(crate) fn copy_selection_text(range: crate::tui::CopySelectionRange) -> Option<String> {
    if range.start.pane != range.end.pane {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(range.start.pane)?;
    let (start, end) =
        if (range.start.abs_line, range.start.column) <= (range.end.abs_line, range.end.column) {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };

    if start.abs_line >= snapshot.wrapped_plain_line_count()
        || end.abs_line >= snapshot.wrapped_plain_line_count()
    {
        return None;
    }

    copy_selection::copy_selection_text_any(&snapshot, start, end)
}

/// Compute `(char_count, line_count)` for the current copy selection without
/// allocating the full joined selection string. Mirrors `copy_selection_text`
/// so the status line "N chars · M lines" matches what would be copied, but is
/// allocation-free so it can run cheaply on every render frame / drag move.
pub(crate) fn copy_selection_metrics(
    range: crate::tui::CopySelectionRange,
) -> Option<(usize, usize)> {
    if range.start.pane != range.end.pane {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(range.start.pane)?;
    let (start, end) =
        if (range.start.abs_line, range.start.column) <= (range.end.abs_line, range.end.column) {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };

    if start.abs_line >= snapshot.wrapped_plain_line_count()
        || end.abs_line >= snapshot.wrapped_plain_line_count()
    {
        return None;
    }

    if let Some(metrics) =
        copy_selection::copy_selection_metrics_from_raw_lines(&snapshot, start, end)
    {
        return Some(metrics);
    }

    // Fallback for selections that start on unmapped chrome. Rare, so the
    // allocation is acceptable and keeps metrics identical to copied text.
    let text = copy_selection::copy_selection_text_from_wrapped_lines(&snapshot, start, end)?;
    Some((text.chars().count(), text.split('\n').count().max(1)))
}
