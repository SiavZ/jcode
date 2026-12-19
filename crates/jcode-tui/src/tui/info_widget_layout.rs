// Purpose: Carry resident widgets along transcript lines and repack uncovered margin pockets when content moves.
// Invariants: Keep hidden slots reserved during churn. Respect the synthetic top band and do not let stale margin rows extend below the viewport.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_chrome_tests.rs
use super::info_widget::{
    InfoWidgetData, Side, WidgetKind, WidgetPlacement, calculate_widget_height,
    is_overview_mergeable,
};
use ratatui::layout::Rect;
use std::collections::HashSet;
#[path = "info_widget_layout_geometry.rs"]
mod geometry;
#[path = "info_widget_layout_packing.rs"]
mod packing;
pub use geometry::Margins;
pub(crate) use geometry::{PlacementOutcome, WidgetAnchor};
use packing::*;

/// How many consecutive frames a widget may stay hidden-in-place before its
/// anchor is abandoned and Phase 2 is allowed to re-home it elsewhere.
///
/// Under the resident model a widget's rows are bound to transcript lines, so
/// the content beneath it is normally invariant and hiding only happens when
/// that content actively re-renders (streaming region, collapse/expand,
/// markdown refresh). Residents wait that churn out rather than teleporting,
/// so this is generous: it exists only as a backstop for content that
/// permanently grew over the slot.
const MAX_HIDDEN_FRAMES: u16 = 120;

/// Anchor-aware placement. Widgets behave like a pinned HUD: each holds the exact
/// screen slot recorded in its anchor for as long as that slot can show it, only
/// shrinking (with hysteresis) or hiding-in-place when a wide line scrolls under
/// it, and only re-homing via Phase 2 after the slot has been unusable for
/// [`MAX_HIDDEN_FRAMES`]. This is what stops widgets from jumping while scrolling.
pub(crate) fn calculate_placements_anchored(
    messages_area: Rect,
    margins: &Margins,
    data: &InfoWidgetData,
    enabled: bool,
    prev_anchors: &[WidgetAnchor],
) -> PlacementOutcome {
    if !enabled || messages_area.height == 0 || messages_area.width == 0 {
        return PlacementOutcome {
            visible: Vec::new(),
            anchors: Vec::new(),
        };
    }

    let available = data.available_widgets();
    if available.is_empty() {
        return PlacementOutcome {
            visible: Vec::new(),
            anchors: Vec::new(),
        };
    }
    let mut margin_spaces: Vec<MarginSpace> = Vec::new();
    if !margins.right_widths.is_empty() {
        // Keep look-ahead stability when it fits the highest-priority visible card.
        // Otherwise use current widths so small reliable pockets cannot hide it.
        // Phase 1 always sizes pinned widgets against current widths.
        let mut dock = dock_widths_with_fallback(
            margins.right_dock_widths(),
            &margins.right_widths,
            &available,
            data,
        );
        // Never dock below the messages area: a margin profile longer than the
        // area (caller bug or stale data) must not let a widget escape the
        // viewport and draw over the input/status rows beneath it.
        dock.truncate(messages_area.height as usize);
        margin_spaces.push(MarginSpace {
            side: Side::Right,
            widths: dock,
            x_offset: messages_area.x + messages_area.width,
        });
    }
    if margins.centered && !margins.left_widths.is_empty() {
        let mut dock = dock_widths_with_fallback(
            margins.left_dock_widths(),
            &margins.left_widths,
            &available,
            data,
        );
        dock.truncate(messages_area.height as usize);
        margin_spaces.push(MarginSpace {
            side: Side::Left,
            widths: dock,
            x_offset: messages_area.x,
        });
    }

    // Format: (side, top, height, width, x_offset, margin_index)
    let mut all_rects = candidate_rects(&margin_spaces, messages_area);

    let mut placements: Vec<WidgetPlacement> = Vec::new();
    // Anchors to carry into the next frame, keyed by widget kind.
    let mut next_anchors: Vec<WidgetAnchor> = Vec::new();
    let mut kept: HashSet<WidgetKind> = HashSet::new();
    // Widgets whose anchor is still alive (visible or hidden-in-place) and which
    // therefore must NOT be re-homed by Phase 2 this frame.
    let mut anchored: HashSet<WidgetKind> = HashSet::new();
    // Overview "merges" several smaller widgets (model, context, ...). Those
    // mergeable widgets must be suppressed only when Overview is *actually shown*
    // this frame, not merely requested. While Overview is hidden-in-place (its slot
    // is temporarily covered by a wide line) the small widgets are NOT the right
    // fallback either, because Overview will pop back; but if Overview never had a
    // slot at all, the small widgets are the real content and must anchor normally.
    // We process the Overview anchor first so this flag is known before the small
    // widgets are considered.
    let mut overview_active = false;

    // Order anchors so Overview is resolved before any mergeable widget.
    let mut ordered_anchors: Vec<&WidgetAnchor> = prev_anchors.iter().collect();
    ordered_anchors.sort_by_key(|a| match a.placement.kind {
        WidgetKind::Overview => 0,
        _ => 1,
    });
    // Rows already taken this frame on each side, so a resident that slides
    // to dodge text never lands on another resident.
    let mut claimed: Vec<(WidgetKind, Side, usize, usize)> = Vec::new();

    // Phase 1: hold each anchored widget in its exact recorded slot.
    //
    // The viewport's free-width profile churns line-by-line as ragged content
    // scrolls under fixed screen rows. The old code bailed as soon as the content
    // under a widget grew a few columns, which sent the widget to Phase 2 where it
    // teleported into whatever the largest empty pocket happened to be that frame -
    // the distracting jump. Instead, a placed widget now holds its exact screen
    // slot as long as that slot can still show it at >= MIN_WIDGET_WIDTH, so it
    // never moves for width reasons. Width only *shrinks* immediately when the slot
    // narrows and *grows back* with hysteresis, so the left edge does not jitter.
    for anchor in ordered_anchors {
        let prev = &anchor.placement;
        if !available.contains(&prev.kind) || prev.rect.height <= 2 {
            continue;
        }
        if overview_active && is_overview_mergeable(prev.kind) {
            continue;
        }
        if kept.contains(&prev.kind) || anchored.contains(&prev.kind) {
            // Already handled (duplicate anchor for the same kind).
            continue;
        }

        // Resolve which screen row the widget occupies this frame.
        //
        // Content-anchored (the user is scrolling): the widget is pinned to a
        // transcript line (`anchor.content_top`) and rides with it, so it sticks to
        // the same pocket of negative space and simply scrolls along with the text
        // rather than churning against a fixed screen row. Because the rows it now
        // covers map back to the *same* content lines, the free-width profile under
        // it is invariant frame-to-frame, so its width is stable too. If its content
        // line has scrolled above the viewport, drop the anchor and let Phase 2 home
        // a fresh widget into the newly exposed space.
        //
        // Screen-anchored (pinned at the bottom / streaming): hold the exact screen
        // row as before, and refresh `content_top` so a later switch into scrolling
        // hands off seamlessly.
        let height = prev.rect.height as usize;
        let widths = match prev.side {
            Side::Right => &margins.right_widths,
            Side::Left => &margins.left_widths,
        };
        // Rows this widget may occupy: below the synthetic top band, inside the
        // messages area, and inside the measured margin profile.
        let first_row = margins.content_start_row;
        let row_limit = widths.len().min(messages_area.height as usize);
        if height == 0 || first_row + height > row_limit {
            continue;
        }
        let last_start = row_limit - height;
        let fit_at = |start: usize| -> u16 {
            widths[start..start + height]
                .iter()
                .copied()
                .min()
                .unwrap_or(0)
                .min(MAX_WIDGET_WIDTH)
                .min(messages_area.width)
        };

        // Resident + sticky. The widget rides its transcript line, so it scrolls
        // with the text it was placed beside. When that line leaves the viewport
        // the widget stops at the edge instead of being dropped: dropping it made
        // every scroll re-home it into whatever pocket had settled that frame,
        // which usually could not fit the whole Overview, so it came back as
        // scattered Context / KV / Model boxes. Once it is stuck at the edge it
        // stays there: re-binding it to the line under it would carry it away
        // from the edge on the next scroll and it would snap back, over and over.
        let desired = anchor.content_top as isize - margins.scroll_top as isize;
        let clamped = desired.clamp(first_row as isize, last_start as isize) as usize;
        // Prefer the row it wants, then the nearest row that fits the whole
        // box. Moving it whole beats hiding it (flicker) or letting Phase 2
        // split it into separate Context / KV / Model boxes.
        let free_of_others = |start: usize| {
            claimed
                .iter()
                .all(|&(_, side, s, e)| side != prev.side || start + height <= s || start >= e)
        };
        let slot = (0..=last_start - first_row)
            .flat_map(|d| {
                let below = clamped + d;
                let above = clamped.checked_sub(d).filter(|&r| r >= first_row && d > 0);
                [Some(below).filter(|&r| r <= last_start), above]
            })
            .flatten()
            .find(|&start| fit_at(start) >= MIN_WIDGET_WIDTH && free_of_others(start));
        let row_start = slot.unwrap_or(clamped);
        let row_end = row_start + height;
        let target_y = messages_area.y.saturating_add(row_start as u16);
        // Keep riding the original line while it is on screen and unobstructed.
        // Otherwise remember the line it wanted, not the one it was pushed to:
        // binding to the pushed-to line makes it drift with that text and snap
        // back each frame (a saw-tooth at the edge).
        let content_top = if row_start as isize == desired {
            anchor.content_top
        } else {
            anchor
                .content_top
                .min(margins.scroll_top + last_start)
                .max(margins.scroll_top + first_row)
        };

        // Widest the widget can be without overrunning the text on any of its rows.
        let fit_width = fit_at(row_start);
        let renderable = slot.is_some() && fit_width >= MIN_WIDGET_WIDTH;

        // Width is monotonic non-increasing for the life of an anchor: it shrinks to
        // clear newly-wide content but never grows back while pinned. Growing would
        // move a right-anchored widget's left edge inward every time the margin
        // breathed, which reads as horizontal jitter on ragged content. The widget
        // settles to the narrowest width its slot ever required and then holds. It
        // only widens again by re-homing (a fresh Phase 2 placement).
        let kept_width = if !renderable {
            prev.rect.width
        } else {
            fit_width.min(prev.rect.width)
        };

        if !renderable || kept_width < MIN_WIDGET_WIDTH {
            // The slot can't show the widget this frame (a wide line scrolled under
            // it). Keep the anchor and hide in place so it returns to the same spot
            // when the wide line passes - unless it has been hidden too long, in
            // which case we abandon the anchor and let Phase 2 re-home it.
            //
            // "Too long" is counted in frames, and an idle client draws very few:
            // a header row that permanently grew over the slot (the `mcp:` line
            // arriving with History) hid the Overview for good. Only content that
            // is still re-rendering (streaming, or a scroll in progress) is worth
            // waiting out; settled content re-homes the widget right away.
            let hidden_frames = anchor.hidden_frames.saturating_add(1);
            let content_settled = !margins.content_churning;
            if hidden_frames <= MAX_HIDDEN_FRAMES && !content_settled {
                anchored.insert(prev.kind);
                next_anchors.push(WidgetAnchor {
                    placement: prev.clone(),
                    hidden_frames,
                    // Remember where it wanted to be, so it reappears there.
                    content_top: anchor.content_top,
                });
                // Overview will pop back into its slot, so keep suppressing its
                // mergeable widgets while it is only transiently hidden.
                if prev.kind == WidgetKind::Overview {
                    overview_active = true;
                }
                // Reserve the hidden widget's rows so Phase 2 cannot drop another
                // widget into the slot it will reclaim next frame; otherwise the
                // returning widget would overlap whatever took its place.
                reserve_rows(&mut all_rects, prev.side, row_start, row_end);
                claimed.push((prev.kind, prev.side, row_start, row_end));
            }
            continue;
        }

        // The slot was sized for the content at placement time, but content can
        // grow under a resident widget (History adds a session row to the
        // Overview, a todo appears, usage loads). A widget whose body no longer
        // fits its slot used to render nothing while still holding the slot,
        // which also kept Phase 2 from re-homing it: the Overview vanished for
        // good right after startup. Grow the slot in place into free rows
        // directly above or below when there are any (the render path truncates
        // when there are not, so the widget never disappears).
        let needed =
            calculate_widget_height(prev.kind, data, kept_width, messages_area.height) as usize;
        let (row_start, row_end, target_y, content_top) = {
            if needed > height {
                let extra = needed - height;
                let limit = widths.len().min(messages_area.height as usize);
                let occupied = |start: usize, end: usize| {
                    placements.iter().any(|p: &WidgetPlacement| {
                        p.side == prev.side && {
                            let top = p.rect.y.saturating_sub(messages_area.y) as usize;
                            top < end && start < top + p.rect.height as usize
                        }
                    }) || prev_anchors.iter().any(|other| {
                        other.placement.kind != prev.kind
                            && other.placement.side == prev.side
                            && other.content_top >= margins.scroll_top
                            && {
                                let top = other.content_top - margins.scroll_top;
                                top < end && start < top + other.placement.rect.height as usize
                            }
                    })
                };
                let free = |start: usize, end: usize| {
                    end <= limit
                        && widths[start..end].iter().all(|&w| w >= kept_width)
                        && !occupied(start, end)
                };
                if row_start.saturating_sub(first_row) >= extra
                    && free(row_start - extra, row_start)
                {
                    let start = row_start - extra;
                    (
                        start,
                        row_end,
                        messages_area.y.saturating_add(start as u16),
                        content_top - extra,
                    )
                } else if free(row_end, row_end + extra) {
                    (row_start, row_end + extra, target_y, content_top)
                } else {
                    (row_start, row_end, target_y, content_top)
                }
            } else {
                (row_start, row_end, target_y, content_top)
            }
        };

        // A clipped Overview suppresses the individual cards it represents.
        if prev.kind == WidgetKind::Overview && row_end - row_start < needed {
            continue;
        }

        let kept_x = match prev.side {
            Side::Right => messages_area
                .x
                .saturating_add(messages_area.width)
                .saturating_sub(kept_width),
            Side::Left => messages_area.x,
        };
        let placement = WidgetPlacement {
            kind: prev.kind,
            rect: Rect::new(kept_x, target_y, kept_width, (row_end - row_start) as u16),
            side: prev.side,
        };
        placements.push(placement.clone());
        next_anchors.push(WidgetAnchor {
            placement,
            hidden_frames: 0,
            content_top,
        });
        kept.insert(prev.kind);
        anchored.insert(prev.kind);
        if prev.kind == WidgetKind::Overview {
            overview_active = true;
        }

        reserve_rows(&mut all_rects, prev.side, row_start, row_end);
        claimed.push((prev.kind, prev.side, row_start, row_end));
    }

    let mut phase = Phase2State {
        placements,
        next_anchors,
        held: &anchored,
        all_rects,
    };

    // Re-merge. When Overview's parts were docked as separate boxes (space was
    // scarce) and no Overview is held, try seating one Overview instead: run
    // Phase 2 on a copy with the parts Overview renders retired, their rows
    // released, and every other held widget (visible or hidden-in-place) still
    // reserving its rows. Commit only if that trial actually places Overview -
    // a higher-priority widget (e.g. Diagrams) may claim the pocket first - so
    // no information ever disappears. Swarm and compaction are Overview-
    // suppressed but not rendered by it, so they are never retired.
    if !overview_active && available.contains(&WidgetKind::Overview) {
        let retired: HashSet<WidgetKind> = phase
            .placements
            .iter()
            .map(|p| p.kind)
            .filter(|&kind| overview_renders(kind))
            .collect();
        if !retired.is_empty() {
            let held: HashSet<WidgetKind> = anchored.difference(&retired).copied().collect();
            let mut freed = candidate_rects(&margin_spaces, messages_area);
            // Keep the exact Phase 1 slots, including hidden residents.
            for &(kind, side, start, end) in &claimed {
                if !retired.contains(&kind) {
                    reserve_rows(&mut freed, side, start, end);
                }
            }
            let mut trial = Phase2State {
                placements: phase
                    .placements
                    .iter()
                    .filter(|p| !retired.contains(&p.kind))
                    .cloned()
                    .collect(),
                next_anchors: phase
                    .next_anchors
                    .iter()
                    .filter(|a| !retired.contains(&a.placement.kind))
                    .cloned()
                    .collect(),
                held: &held,
                all_rects: freed,
            };
            let ctx = Phase2Context {
                available: &available,
                data,
                margins,
                margin_spaces: &margin_spaces,
                messages_area,
            };
            if place_remaining(&mut trial, &ctx, false) {
                return PlacementOutcome {
                    visible: trial.placements,
                    anchors: trial.next_anchors,
                };
            }
        }
    }

    let ctx = Phase2Context {
        available: &available,
        data,
        margins,
        margin_spaces: &margin_spaces,
        messages_area,
    };
    place_remaining(&mut phase, &ctx, overview_active);
    PlacementOutcome {
        visible: phase.placements,
        anchors: phase.next_anchors,
    }
}

#[cfg(test)]
#[path = "info_widget_layout_tests.rs"]
mod tests;
