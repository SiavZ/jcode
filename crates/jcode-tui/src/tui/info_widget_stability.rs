// Purpose: Drive anchored placement over synthetic transcript widths and expose motion reports for live and simulated frames.
// Invariants: Carry anchors between simulated frames and use the same viewport height for placement and motion analysis.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_stability.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability_analysis.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability_tests.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_stability.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability_tests.rs
// └── crates/jcode-tui/src/tui/mod.rs
//! Quantifying info-widget movement during scrolling.
//!
//! Info widgets are placed into the "negative space" (free width to the right/left
//! of the rendered text) of the *currently visible* viewport, anchored to absolute
//! screen rows. As the user scrolls, the per-row free-width profile changes line by
//! line, so a widget that fit at one screen position may reflow or jump elsewhere.
//! That reflow is the "distracting movement" users report.
//!
//! This module turns that distraction into deterministic numbers so it can be
//! measured and A/B-tested. It exposes:
//!
//! * [`analyze_frames`] - given the widget placements observed across a sequence of
//!   scroll frames, compute movement/flicker metrics. This is the shared analyzer
//!   used by both the synthetic simulation here and the live debug bench.
//! * [`simulate_scroll`] - drive the real layout algorithm over a synthetic content
//!   width profile, one scroll line at a time, producing the frame sequence.

use super::info_widget::InfoWidgetData;
use super::info_widget_layout::{Margins, WidgetAnchor, calculate_placements_anchored};
use ratatui::layout::Rect;
#[path = "info_widget_stability_analysis.rs"]
mod analysis;
pub use analysis::*;

/// Drive the real layout algorithm over a synthetic content-width profile, scrolling
/// one content line at a time, and return the placements observed at each scroll
/// position. `content_widths[i]` is the rendered text width of content line `i`.
///
/// This faithfully exercises the production [`calculate_placements`] including the
/// sticky carry-over pass, so the resulting metrics reflect the real algorithm.
pub fn simulate_scroll(
    content_widths: &[u16],
    area_width: u16,
    viewport_height: u16,
    data: &InfoWidgetData,
) -> Vec<Vec<PlacedRect>> {
    simulate_scroll_mode(
        content_widths,
        area_width,
        viewport_height,
        data,
        SimMode::Anchored,
    )
}

/// Placement strategy to simulate, for A/B comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimMode {
    /// Production behaviour: carry anchors across frames (HUD pinning + hide-in-place).
    Anchored,
    /// "Maximize info every instant": re-solve from scratch each frame with no
    /// memory, so every frame independently fills the largest available pockets.
    /// This is the greedy ideal the stable layout is measured against.
    Greedy,
    /// Anchored carry PLUS look-ahead sizing: each row's free width is the minimum
    /// over a `±window` band of content lines, so a docked widget is pre-sized to
    /// clear long lines before they scroll under it. Eliminates the resize/blink.
    LookAhead(u16),
    /// Look-ahead sizing with NO anchor carry (re-solve each frame). Isolates how
    /// much stability comes from the smoothed profile alone vs the anchor logic.
    LookAheadFresh(u16),
    /// Anchored carry PLUS content anchoring. Since the resident model made
    /// content anchoring unconditional, this is now identical to `Anchored` and
    /// kept only so existing A/B benches keep compiling.
    ContentAnchored,
}

/// Build the per-row free-width profile for `scroll`. When `window > 0`, each row's
/// value is the *minimum* free width over the content lines `[line-window,
/// line+window]`, i.e. the width that stays safe across `±window` scroll steps.
/// `window == 0` reproduces the instantaneous profile.
fn right_widths_for_scroll(
    content_widths: &[u16],
    area_width: u16,
    scroll: usize,
    view: usize,
    window: u16,
) -> Vec<u16> {
    let w = window as usize;
    let total = content_widths.len();
    let used_at = |line: usize| -> u16 {
        content_widths
            .get(line)
            .copied()
            .unwrap_or(0)
            .min(area_width)
    };
    let mut right = Vec::with_capacity(view);
    for row in 0..view {
        let center = scroll + row;
        // Worst-case (max) used width across the look-ahead band -> min free width.
        let lo = center.saturating_sub(w);
        let hi = (center + w).min(total.saturating_sub(1));
        let mut max_used = 0u16;
        for line in lo..=hi {
            max_used = max_used.max(used_at(line));
        }
        right.push(area_width.saturating_sub(max_used));
    }
    right
}

/// Like [`simulate_scroll`] but lets the caller pick the placement strategy so the
/// stable (anchored) and greedy (max-info) layouts can be compared head to head.
pub fn simulate_scroll_mode(
    content_widths: &[u16],
    area_width: u16,
    viewport_height: u16,
    data: &InfoWidgetData,
    mode: SimMode,
) -> Vec<Vec<PlacedRect>> {
    let mut frames: Vec<Vec<PlacedRect>> = Vec::new();
    if area_width == 0 || viewport_height == 0 || content_widths.is_empty() {
        return frames;
    }

    let total_lines = content_widths.len();
    let view = viewport_height as usize;
    let max_scroll = total_lines.saturating_sub(view);
    let area = Rect::new(0, 0, area_width, viewport_height);
    let window = match mode {
        SimMode::LookAhead(w) | SimMode::LookAheadFresh(w) => w,
        _ => 0,
    };
    let greedy = matches!(mode, SimMode::Greedy | SimMode::LookAheadFresh(_));

    // Carry anchors across frames exactly like the live renderer does, so the
    // HUD pinning / hide-in-place behaviour is exercised identically.
    let mut anchors: Vec<WidgetAnchor> = Vec::new();

    for scroll in 0..=max_scroll {
        let right_widths = right_widths_for_scroll(content_widths, area_width, scroll, view, 0);
        let right_reliable = if window > 0 {
            right_widths_for_scroll(content_widths, area_width, scroll, view, window)
        } else {
            Vec::new()
        };
        let margins = Margins {
            right_widths,
            left_widths: Vec::new(),
            centered: false,
            right_reliable,
            left_reliable: Vec::new(),
            scroll_top: scroll,
            content_start_row: 0,
            // Every simulated frame is mid-scroll.
            content_churning: true,
        };
        // Greedy mode forgets all anchors each frame, so every frame independently
        // maximizes coverage (the old "fill the biggest pocket now" philosophy).
        let prev: &[WidgetAnchor] = if greedy { &[] } else { &anchors };
        let outcome = calculate_placements_anchored(area, &margins, data, true, prev);
        frames.push(
            outcome
                .visible
                .iter()
                .map(PlacedRect::from_placement)
                .collect(),
        );
        anchors = outcome.anchors;
    }

    frames
}

/// Convenience: simulate a scroll and return the aggregate report.
pub fn measure_scroll(
    content_widths: &[u16],
    area_width: u16,
    viewport_height: u16,
    data: &InfoWidgetData,
) -> StabilityReport {
    let frames = simulate_scroll(content_widths, area_width, viewport_height, data);
    let scroll_tops: Vec<i64> = (0..frames.len() as i64).collect();
    analyze_frames_with_viewport(&frames, &scroll_tops, Some(viewport_height))
}

/// Convenience: simulate a scroll in a specific mode and return the report.
pub fn measure_scroll_mode(
    content_widths: &[u16],
    area_width: u16,
    viewport_height: u16,
    data: &InfoWidgetData,
    mode: SimMode,
) -> StabilityReport {
    let frames = simulate_scroll_mode(content_widths, area_width, viewport_height, data, mode);
    let scroll_tops: Vec<i64> = (0..frames.len() as i64).collect();
    analyze_frames_with_viewport(&frames, &scroll_tops, Some(viewport_height))
}

#[cfg(test)]
#[path = "info_widget_stability_tests.rs"]
mod tests;
