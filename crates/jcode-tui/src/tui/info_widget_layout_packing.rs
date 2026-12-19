// Purpose: Find free rectangles, reserve occupied rows and seat remaining widgets by priority and side.
// Invariants: Clamp candidate width to the viewport. Retire only sections actually represented by a placed overview.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// └── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
use super::geometry::{Margins, WidgetAnchor};
use crate::tui::info_widget::{
    InfoWidgetData, Side, WidgetKind, WidgetPlacement, calculate_widget_height,
    is_overview_mergeable,
};
use ratatui::layout::Rect;
use std::collections::HashSet;

/// Minimum width needed to show the widget.
pub(super) const MIN_WIDGET_WIDTH: u16 = 24;
/// Maximum width the widget can take.
pub(super) const MAX_WIDGET_WIDTH: u16 = 40;
/// Minimum height needed to show the widget.
const MIN_WIDGET_HEIGHT: u16 = 3;

/// Available margin space on one side.
#[derive(Debug, Clone)]
pub(super) struct MarginSpace {
    pub(super) side: Side,
    /// Free width for each row (index = row from top of messages area).
    pub(super) widths: Vec<u16>,
    /// X offset where this margin starts.
    pub(super) x_offset: u16,
}

/// Prefer look-ahead space when it can host the first widget that fits visibly.
pub(super) fn dock_widths_with_fallback(
    reliable: &[u16],
    instant: &[u16],
    available: &[WidgetKind],
    data: &InfoWidgetData,
) -> Vec<u16> {
    if reliable.is_empty() {
        return instant.to_vec();
    }
    let visible_rects = find_all_empty_rects(instant, MIN_WIDGET_WIDTH, MIN_WIDGET_HEIGHT);
    let Some(required_height) = available
        .iter()
        .map(|&kind| phase2_min_height(kind, data))
        .find(|needed| {
            visible_rects
                .iter()
                .any(|&(_, height, _)| height >= *needed)
        })
    else {
        return instant.to_vec();
    };
    let reliable_has_dock =
        !find_all_empty_rects(reliable, MIN_WIDGET_WIDTH, required_height).is_empty();
    if reliable_has_dock {
        reliable.to_vec()
    } else {
        instant.to_vec()
    }
}

/// Mutable Phase 2 state: what is placed so far, the anchors to carry over,
/// widgets already held by Phase 1, and the free pockets left to dock into.
pub(super) struct Phase2State<'a> {
    pub(super) placements: Vec<WidgetPlacement>,
    pub(super) next_anchors: Vec<WidgetAnchor>,
    pub(super) held: &'a HashSet<WidgetKind>,
    pub(super) all_rects: Vec<(Side, u16, u16, u16, u16, usize)>,
}

/// Read-only inputs Phase 2 needs.
pub(super) struct Phase2Context<'a> {
    pub(super) available: &'a [WidgetKind],
    pub(super) data: &'a InfoWidgetData,
    pub(super) margins: &'a Margins,
    pub(super) margin_spaces: &'a [MarginSpace],
    pub(super) messages_area: Rect,
}

/// Phase 2: greedily place remaining widgets. Returns whether Overview was
/// placed in this pass.
///
/// `overview_active` covers the case where Overview is already shown OR only
/// hidden-in-place; in both cases its mergeable widgets (model/context/...) are
/// suppressed so they don't pop in at a *different* location while Overview is
/// momentarily covered. `overview_placed` additionally covers a brand-new
/// Overview placed within this very pass.
pub(super) fn place_remaining(
    state: &mut Phase2State<'_>,
    ctx: &Phase2Context<'_>,
    overview_active: bool,
) -> bool {
    let Phase2Context {
        available,
        data,
        margins,
        margin_spaces,
        messages_area,
    } = *ctx;
    let mut overview_placed = overview_active;
    let mut placed_overview_now = false;
    let placements = &mut state.placements;
    let next_anchors = &mut state.next_anchors;
    let all_rects = &mut state.all_rects;
    for &kind in available {
        let held = state.held.contains(&kind)
            || placements.iter().any(|p| p.kind == kind)
            || next_anchors.iter().any(|a| a.placement.kind == kind);
        if held || (overview_placed && is_overview_mergeable(kind)) {
            continue;
        }

        let min_h = phase2_min_height(kind, data);
        let preferred = kind.preferred_side();
        let mut best_idx: Option<usize> = None;
        let full_height = (kind == WidgetKind::ModelInfo && data.window_account.is_some())
            .then(|| calculate_widget_height(kind, data, MAX_WIDGET_WIDTH, u16::MAX));
        let mut best_score = (false, i32::MIN);

        for (idx, &(side, _top, height, width, _x, _margin_idx)) in all_rects.iter().enumerate() {
            if height < min_h || width < MIN_WIDGET_WIDTH {
                continue;
            }

            let mut score = -((height as i32 * width as i32) / 10);
            if side == preferred {
                score += 1000;
            }
            let score = (full_height.is_none_or(|needed| height >= needed), score);
            if score > best_score {
                best_score = score;
                best_idx = Some(idx);
            }
        }

        let Some(idx) = best_idx else {
            continue;
        };

        let (side, top, height, width, x, margin_idx) = all_rects[idx];
        let widget_height = calculate_widget_height(kind, data, width, height);
        if widget_height <= 2 {
            continue;
        }

        // Seat the widget at the *bottom* of the pocket so it has the maximum
        // runway to ride upward with the transcript before scrolling off the top -
        // a widget born at the pocket's top row would fall off and re-home every
        // frame (a constant recycle). The leftover free space is the region above.
        let placed_top = top + height.saturating_sub(widget_height);

        let placement = WidgetPlacement {
            kind,
            rect: Rect::new(x, messages_area.y + placed_top, width, widget_height),
            side,
        };
        placements.push(placement.clone());
        next_anchors.push(WidgetAnchor {
            placement,
            hidden_frames: 0,
            // Bind this fresh widget to the transcript line currently under its top
            // row, so the moment the user keeps scrolling it rides with the content.
            content_top: margins.scroll_top + placed_top as usize,
        });
        if kind == WidgetKind::Overview {
            overview_placed = true;
            placed_overview_now = true;
        }

        let remaining_height = height.saturating_sub(widget_height);
        if remaining_height < MIN_WIDGET_HEIGHT {
            all_rects[idx].2 = 0;
            continue;
        }

        // The leftover pocket is the region above the bottom-seated widget.
        let new_top = top;
        all_rects[idx].1 = new_top;
        all_rects[idx].2 = remaining_height;

        let margin = &margin_spaces[margin_idx];
        let new_end = (new_top as usize + remaining_height as usize).min(margin.widths.len());
        if new_top as usize >= new_end {
            all_rects[idx].2 = 0;
            continue;
        }

        let actual_min_width = margin.widths[new_top as usize..new_end]
            .iter()
            .copied()
            .min()
            .unwrap_or(0);
        let new_min_width = actual_min_width
            .min(MAX_WIDGET_WIDTH)
            .min(messages_area.width);
        all_rects[idx].3 = new_min_width;
        all_rects[idx].4 = match side {
            Side::Right => margin.x_offset.saturating_sub(new_min_width),
            Side::Left => margin.x_offset,
        };
    }
    if overview_placed {
        placements.retain(|placement| !overview_renders(placement.kind));
        next_anchors.retain(|anchor| !overview_renders(anchor.placement.kind));
    }
    placed_overview_now
}

/// Every empty margin pocket a widget could dock in, before any anchored widget
/// reserves rows. Entries are `(side, top, height, width, x, margin_index)`.
pub(super) fn candidate_rects(
    margin_spaces: &[MarginSpace],
    messages_area: Rect,
) -> Vec<(Side, u16, u16, u16, u16, usize)> {
    let mut all_rects = Vec::new();
    for (margin_idx, margin) in margin_spaces.iter().enumerate() {
        let rects = find_all_empty_rects(&margin.widths, MIN_WIDGET_WIDTH, MIN_WIDGET_HEIGHT);
        for (top, height, width) in rects {
            // Clamp to the area width as well: a margin profile reporting more
            // free width than the area is wide (caller bug) must not produce a
            // rect that pokes out of the viewport and panics the renderer.
            let clamped_width = width.min(MAX_WIDGET_WIDTH).min(messages_area.width);
            let x = match margin.side {
                Side::Right => margin.x_offset.saturating_sub(clamped_width),
                Side::Left => margin.x_offset,
            };
            all_rects.push((margin.side, top, height, clamped_width, x, margin_idx));
        }
    }
    all_rects
}

/// Parts whose information the Overview box actually renders (see
/// `compact_overview_height`). Only these may be retired in favour of a merged
/// Overview: swarm and compaction are Overview-suppressed but not shown in it.
pub(super) fn overview_renders(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::ModelInfo
            | WidgetKind::BackgroundTasks
            | WidgetKind::UsageLimits
            | WidgetKind::KvCache
            | WidgetKind::GitStatus
    )
}

/// Smallest pocket (in rows, borders included) Phase 2 may seat `kind` in.
///
/// Overview's static floor (8 content rows + borders = 10) is far taller than
/// what it actually renders for a typical session (model + context is ~5
/// rows). Gating on the floor meant a ragged transcript with no 10-row pocket
/// never got the combined box, and its parts were scattered down the margin as
/// separate boxes instead. Use its real rendered height at full width.
pub(super) fn phase2_min_height(kind: WidgetKind, data: &InfoWidgetData) -> u16 {
    let floor = kind.min_height() + 2;
    if kind != WidgetKind::Overview {
        return floor;
    }
    let natural = calculate_widget_height(kind, data, MAX_WIDGET_WIDTH, u16::MAX);
    if natural > 2 {
        natural.min(floor)
    } else {
        floor
    }
}

/// Carve the rows `[row_start, row_end)` on `side` out of the candidate empty
/// rectangles so Phase 2 cannot place another widget into space already claimed by
/// an anchored widget - whether that widget is visible this frame or only
/// hidden-in-place. `all_rects` entries are `(side, top, height, width, x, margin)`.
pub(super) fn reserve_rows(
    all_rects: &mut [(Side, u16, u16, u16, u16, usize)],
    side: Side,
    row_start: usize,
    row_end: usize,
) {
    for rect in all_rects.iter_mut() {
        if rect.2 == 0 || rect.0 != side {
            continue;
        }
        let rect_start = rect.1 as usize;
        let rect_end = rect_start + rect.2 as usize;
        if row_start >= rect_end || row_end <= rect_start {
            continue;
        }

        if row_start <= rect_start && row_end >= rect_end {
            // Fully covered: remove the rect.
            rect.2 = 0;
        } else if row_start <= rect_start {
            // Covered from the top: push the top down past the reserved rows.
            let trim = (row_end - rect_start) as u16;
            rect.1 += trim;
            rect.2 = rect.2.saturating_sub(trim);
        } else {
            // Covered from the bottom (or middle): keep only the top portion.
            rect.2 = (row_start - rect_start) as u16;
        }
    }
}

/// Find all valid empty rectangles in the margin.
/// Returns a list of `(top_row, height, width)`.
fn find_all_empty_rects(
    free_widths: &[u16],
    min_width: u16,
    min_height: u16,
) -> Vec<(u16, u16, u16)> {
    let mut rects: Vec<(u16, u16, u16)> = Vec::new();
    if free_widths.is_empty() {
        return rects;
    }

    let mut region_start: Option<usize> = None;
    for (i, &width) in free_widths.iter().enumerate() {
        if width >= min_width {
            if region_start.is_none() {
                region_start = Some(i);
            }
        } else if let Some(start) = region_start {
            add_region_rects(&mut rects, free_widths, start, i, min_width, min_height);
            region_start = None;
        }
    }

    if let Some(start) = region_start {
        add_region_rects(
            &mut rects,
            free_widths,
            start,
            free_widths.len(),
            min_width,
            min_height,
        );
    }

    rects
}

fn add_region_rects(
    rects: &mut Vec<(u16, u16, u16)>,
    free_widths: &[u16],
    start: usize,
    end: usize,
    min_width: u16,
    min_height: u16,
) {
    let region_height = end - start;
    if region_height < min_height as usize {
        return;
    }

    let min_w = free_widths[start..end]
        .iter()
        .copied()
        .min()
        .unwrap_or(0)
        .min(MAX_WIDGET_WIDTH);
    if min_w >= min_width {
        rects.push((start as u16, region_height as u16, min_w));
    }
}
