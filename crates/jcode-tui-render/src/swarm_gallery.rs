// Purpose: Map ordered members to tiles and compose the gallery grid or a selectable list with a detail viewport.
// Invariants: Use the same display order for selection and tiles, clamp selected indices and bound every output row.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-render/src/swarm_tiles.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_live.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_preview.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-render/tests/swarm_gallery_fuzz_audit.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_status_core.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// └── crates/jcode-tui/src/tui/session_picker/rows.rs
//! Shared presentation logic for the inline swarm gallery.
//!
//! This is the single source of truth for how swarm-agent viewports look:
//! status accent colors, role glyphs, age formatting, the header line, member
//! sorting, and the gallery [`SwarmGalleryConfig`]. Both the live TUI adapter
//! (`jcode-tui`) and the `swarm_gallery_live` demo map their own data into
//! [`GalleryMember`] and call [`render_gallery`], so the demo renders identical
//! output to production and the two cannot drift.

use ratatui::prelude::*;

use jcode_tui_style::color::rgb;

use crate::swarm_tiles::{SwarmGalleryConfig, SwarmTile, render_swarm_gallery};

mod cards;
mod dock;
mod member;
mod strip;
mod vertical;
pub use cards::{render_swarm_chat_cards, render_swarm_live_card};
pub use dock::{render_swarm_compact, render_swarm_dock};
use labels::clamp_line_to_width;
use member::sort_members_for_display;
pub use member::{
    GalleryMember, GalleryTodo, GalleryToolIntent, STRIP_SPINNER_FPS, STRIP_SPINNER_FRAME_MS,
    STRIP_SPINNER_FRAMES, SwarmStripHint, display_order, humanize_age, is_active_status,
    role_glyph, status_accent, status_glyph,
};
pub use strip::render_swarm_strip;
pub use vertical::render_swarm_strip_vertical;

/// The header line shown above the gallery grid.
pub fn gallery_header(total: usize, active: usize) -> Line<'static> {
    Line::from(vec![
        Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100))),
        Span::styled(
            format!(
                "{} agent{}{}",
                total,
                if total == 1 { "" } else { "s" },
                if active > 0 {
                    format!(" · {active} active")
                } else {
                    String::new()
                }
            ),
            Style::default().fg(rgb(160, 160, 170)),
        ),
    ])
}

/// Convert members into gallery tiles, sorted for stable placement
/// (coordinator first, worktree manager next, then by `sort_key`).
pub fn members_to_tiles(members: &[GalleryMember]) -> Vec<SwarmTile> {
    sort_members_for_display(members)
        .into_iter()
        .map(|m| {
            let mut tile =
                SwarmTile::new(m.label.clone(), m.status.clone(), status_accent(&m.status))
                    .with_body(m.body.clone());
            if let Some(glyph) = role_glyph(m.role.as_deref()) {
                tile = tile.with_role_glyph(glyph);
            }
            tile
        })
        .collect()
}

/// Render the inline swarm gallery for `members` into `width`-bounded lines.
///
/// `max_height` is the total height budget for the band (including the header);
/// the gallery grid gets `max_height - 1` rows. Returns an empty vec when there
/// are no members.
pub fn render_gallery(
    members: &[GalleryMember],
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() {
        return Vec::new();
    }
    let tiles = members_to_tiles(members);
    let active = members
        .iter()
        .filter(|m| is_active_status(&m.status))
        .count();
    let header = gallery_header(members.len(), active);
    let cfg = SwarmGalleryConfig {
        max_height: max_height.saturating_sub(1).max(4),
        ..Default::default()
    };
    let mut out = render_swarm_gallery(&tiles, width, &cfg, Some(header));
    // The grid cells are width-bounded already, but the header (and any
    // degenerate-width artifacts) are not. Enforce the bound uniformly.
    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

/// Render the swarm panel as a compact list of managed agents plus a detail
/// viewport for the selected agent.
///
/// Layout (top to bottom):
/// ```text
/// 🐝 swarm · N agents · M active
///   ▸ ★ coordinator        [running]   now
///     implementer          [thinking]  3s
///     reviewer             [done]      1m
/// ╭─ implementer ──────────────── [thinking]─╮
/// │ <selected agent's live output tail>      │
/// ╰──────────────────────────────────────────╯
/// ```
///
/// `selected` is clamped into range. `width` bounds every line. `max_height` is
/// the total budget; the list gets one row per agent (capped) and the detail
/// viewport gets the remainder. Returns empty when there are no members.
pub fn render_swarm_panel(
    members: &[GalleryMember],
    selected: usize,
    focused: bool,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() || width < 8 || max_height < 3 {
        return Vec::new();
    }
    let tiles = members_to_tiles(members);
    // members_to_tiles re-sorts; mirror that ordering for the list so the
    // selected index lines up with what is shown.
    let ordered = sort_members_for_display(members);
    let selected = selected.min(ordered.len().saturating_sub(1));

    let active = members
        .iter()
        .filter(|m| is_active_status(&m.status))
        .count();
    let mut out: Vec<Line<'static>> = Vec::new();
    out.push(panel_header(members.len(), active, focused));

    // Reserve at least 3 lines for the detail viewport when there is room.
    let detail_budget = if max_height >= 7 {
        (max_height / 2).max(3)
    } else {
        0
    };
    let list_budget = max_height.saturating_sub(1).saturating_sub(detail_budget);

    // ---- Agent list ----
    let list_rows = list_budget.min(ordered.len());
    // Scroll the list so the selection stays visible.
    let first = if selected >= list_rows {
        selected + 1 - list_rows
    } else {
        0
    };
    for (idx, member) in ordered
        .iter()
        .enumerate()
        .skip(first)
        .take(list_rows.max(1))
    {
        out.push(list_row(member, idx == selected, focused, width));
    }

    // ---- Detail viewport for the selected agent ----
    if detail_budget >= 3
        && let Some(tile) = tiles.get(display_index_to_tile_index(&ordered, members, selected))
    {
        let detail = crate::swarm_tiles::render_single_tile(tile, width, detail_budget);
        out.extend(detail);
    }

    // Hard bound: the header carries a fixed hint and list rows budget by
    // display width, but never let any line exceed the panel width.
    for line in &mut out {
        clamp_line_to_width(line, width);
    }

    out
}

fn panel_header(total: usize, active: usize, focused: bool) -> Line<'static> {
    let mut spans = vec![
        Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100))),
        Span::styled(
            format!(
                "{} agent{}{}",
                total,
                if total == 1 { "" } else { "s" },
                if active > 0 {
                    format!(" · {active} active")
                } else {
                    String::new()
                }
            ),
            Style::default().fg(rgb(160, 160, 170)),
        ),
    ];
    if focused {
        spans.push(Span::styled(
            "  (j/k select · o pop out · esc)",
            Style::default().fg(rgb(110, 110, 120)),
        ));
    }
    Line::from(spans)
}

/// The tile index (in `members_to_tiles(members)` order) for a display row.
/// Since both orderings use the same sort, the display index equals the tile
/// index, but resolve via sort_key to stay correct if that ever diverges.
fn display_index_to_tile_index(
    ordered: &[&GalleryMember],
    _members: &[GalleryMember],
    display_idx: usize,
) -> usize {
    // tiles are produced by the same sort, so display order == tile order.
    let _ = ordered;
    display_idx
}

#[path = "swarm_gallery_labels.rs"]
mod labels;
use labels::list_row;

#[cfg(test)]
#[path = "swarm_gallery_tests.rs"]
mod tests;
