// Purpose: Paint placed widgets, map and diagram surfaces, rotating overview pages and their border facts.
// Invariants: Shorten text frames only from the bottom. Skip empty pages and truncate an oversized compact overview to its available rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-workspace/src/workspace_map.rs
// ├── crates/jcode-tui-workspace/src/workspace_map_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// └── crates/jcode-tui/src/tui/info_widget_tests.rs
use super::{
    InfoWidgetData, Side, WidgetKind, WidgetPlacement,
    content::{render_sections, render_widget_content},
    frame::{self, Framed},
    git::changes_legend,
    state,
};
use crate::tui::{
    color_support::rgb,
    info_widget_overview::{InfoPageKind, compute_page_layout},
};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Borders, Paragraph},
};

/// Render all placed widgets
pub fn render_all(frame: &mut Frame, placements: &[WidgetPlacement], data: &InfoWidgetData) {
    for placement in placements {
        render_single_widget(frame, placement, data);
    }
}

/// Shrink a text widget's box so its bottom border hugs the rendered body.
/// The slot can be taller than the body (Overview reserves its tallest page,
/// and resident slots never shrink), which used to leave blank rows inside the
/// border. The top edge stays put so the widget does not jump.
fn tight_rects(rect: Rect, inner: Rect, body_lines: usize) -> (Rect, Rect) {
    let body = (body_lines.min(inner.height as usize)) as u16;
    if body == 0 || body >= inner.height {
        return (rect, inner);
    }
    let trim = inner.height - body;
    (
        Rect {
            height: rect.height - trim,
            ..rect
        },
        Rect {
            height: body,
            ..inner
        },
    )
}

/// Render a single widget at its placement
pub(super) fn render_single_widget(
    frame: &mut Frame,
    placement: &WidgetPlacement,
    data: &InfoWidgetData,
) {
    let rect = placement.rect;

    // Semi-transparent looking border (using dim colors)
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(rgb(70, 70, 80)).dim());
    let inner = block.inner(rect);

    // Diagrams need special handling - render image instead of text
    if placement.kind == WidgetKind::Diagrams {
        let chrome = Framed::default()
            .title(frame::label("◇ Diagram"))
            .footer(frame::dim(diagram_footer(data)));
        frame.render_widget(chrome.apply(block, rect.width), rect);
        render_diagrams_widget(frame, inner, data);
        return;
    }
    if placement.kind == WidgetKind::Overview {
        let Some(framed) = render_overview_framed(data, inner) else {
            return;
        };
        let (rect, inner) = tight_rects(rect, inner, framed.lines.len());
        frame.render_widget(framed.apply(block, rect.width), rect);
        frame.render_widget(Paragraph::new(framed.lines), inner);
        return;
    }
    if placement.kind == WidgetKind::WorkspaceMap {
        if data.workspace_rows.is_empty() || inner.width == 0 || inner.height == 0 {
            return;
        }
        let chrome = Framed::default()
            .title(frame::label("Workspace"))
            .footer(frame::dim(workspace_footer(data)));
        frame.render_widget(chrome.apply(block, rect.width), rect);
        crate::tui::workspace_map_widget::render_workspace_map(
            frame.buffer_mut(),
            inner,
            &data.workspace_rows,
            data.workspace_animation_tick,
        );
        return;
    }
    let framed = render_widget_content(placement.kind, data, inner);
    if framed.is_empty() {
        return;
    }
    let (rect, inner) = tight_rects(rect, inner, framed.lines.len());
    frame.render_widget(framed.apply(block, rect.width), rect);
    frame.render_widget(Paragraph::new(framed.lines), inner);
}

pub(super) fn diagram_footer(data: &InfoWidgetData) -> String {
    let Some(diagram) = data.diagrams.first() else {
        return "image pending".into();
    };
    let dimensions = format!("{}×{}", diagram.width, diagram.height);
    if data.diagrams.len() > 1 {
        format!("{dimensions} · 1/{}", data.diagrams.len())
    } else {
        dimensions
    }
}

fn workspace_footer(data: &InfoWidgetData) -> String {
    use crate::tui::workspace_map::WorkspaceSessionVisualState;
    let (count, running) = data
        .workspace_rows
        .iter()
        .flat_map(|row| &row.sessions)
        .fold((0, 0), |(count, running), session| {
            (
                count + 1,
                running + usize::from(session.state == WorkspaceSessionVisualState::Running),
            )
        });
    let noun = if count == 1 { "session" } else { "sessions" };
    if running > 0 {
        format!("{count} {noun} · {running} running")
    } else {
        format!("{count} {noun}")
    }
}

/// Token headroom complements the status line's context percentage rather
/// than relabeling the Overview or repeating one of its detail rows.
pub(super) fn overview_footer(data: &InfoWidgetData) -> String {
    if data.context_info_stale {
        return "context syncing".into();
    }
    let used = data.observed_context_tokens.or_else(|| {
        data.context_info
            .as_ref()
            .filter(|info| info.total_chars > 0)
            .map(|info| info.estimated_tokens() as u64)
    });
    match (used, data.context_limit) {
        (Some(used), Some(limit)) => {
            let left = (limit as u64).saturating_sub(used);
            let estimate = if data.observed_context_tokens.is_none() {
                "~"
            } else {
                ""
            };
            format!(
                "{}{estimate}{} ctx left",
                if data.historical_context {
                    "saved "
                } else {
                    ""
                },
                crate::kv_cache_monitor::format_token_count(left)
            )
        }
        _ => "context not reported".into(),
    }
}

/// Render mermaid diagrams widget (renders images, not text)
fn render_diagrams_widget(frame: &mut Frame, inner: Rect, data: &InfoWidgetData) {
    if data.diagrams.is_empty() {
        return;
    }

    // For now, just render the first/most recent diagram
    // Could add pagination later for multiple diagrams
    let diagram = &data.diagrams[0];

    // Scale up as well as down so margin diagrams use the whole widget instead
    // of appearing as a small top-left crop in a large panel.
    crate::tui::mermaid::render_image_widget_scale(diagram.hash, inner, frame.buffer_mut(), false);
}

/// Overview: the rotating multi-section page. Border layout: `Overview` or
/// the focused page's name top-left, page dots bottom-right.
pub(super) fn render_overview_framed(data: &InfoWidgetData, inner: Rect) -> Option<Framed> {
    if inner.width == 0 || inner.height == 0 {
        return None;
    }

    let mut overview = data.clone();
    // Keep memory graph and diagram visuals in dedicated widgets.
    overview.memory_info = None;
    overview.diagrams.clear();

    let mut layout = compute_page_layout(&overview, inner.width as usize, inner.height);
    if layout.pages.is_empty() {
        // The slot is shorter than even the compact page (its content grew
        // after placement and there was no room to grow the slot). Show the
        // compact page truncated rather than nothing: an anchored widget that
        // renders empty also keeps its slot, so it would stay invisible.
        let full = compute_page_layout(&overview, inner.width as usize, u16::MAX);
        if let Some(compact) = full
            .pages
            .iter()
            .find(|page| page.kind == InfoPageKind::CompactOnly)
            .copied()
            .or_else(|| full.pages.first().copied())
        {
            layout.pages = vec![compact];
            layout.max_page_height = inner.height;
            layout.show_dots = false;
        }
    }
    if layout.pages.is_empty() || layout.max_page_height == 0 {
        return None;
    }

    let page_index = state::overview_page_index(layout.pages.len())?;
    let page = layout.pages[page_index];
    let mut lines = render_page(page.kind, &overview, inner);

    // If the page rendered no content, bail out to avoid an empty box
    if lines.is_empty() {
        return None;
    }
    lines.truncate(inner.height as usize);

    let title = match page.kind {
        InfoPageKind::CompactOnly => "Overview",
        InfoPageKind::MemoryExpanded => "Overview · memory",
    };
    let mut framed = Framed::body(lines).title(frame::label(title));
    // The Changes section marks agent-edited files; explain the dot here since
    // compact sections have no border of their own. Page dots keep the right.
    if let Some(legend) = changes_legend(data, inner.height) {
        framed = framed.footer(legend);
    }
    if layout.show_dots {
        let mut dots: Vec<Span<'static>> = Vec::new();
        for i in 0..layout.pages.len() {
            if i > 0 {
                dots.push(Span::raw(" "));
            }
            if i == page_index {
                dots.push(Span::styled("●", Style::default().fg(rgb(170, 170, 180))));
            } else {
                dots.push(Span::styled("○", Style::default().fg(rgb(100, 100, 110))));
            }
        }
        framed = framed.footer_right(Line::from(dots));
    }
    Some(framed.footer_if_empty(frame::dim(overview_footer(data))))
}

/// Legacy render function - kept for backwards compatibility
/// Renders the first available widget at the given rect
#[deprecated(note = "Use render_all instead")]
pub fn render(frame: &mut Frame, rect: Rect, data: &InfoWidgetData) {
    // Just render as the first available widget type
    let available = data.available_widgets();
    if available.is_empty() {
        return;
    }

    // Create a temporary placement for the first widget
    let placement = WidgetPlacement {
        kind: available[0],
        rect,
        side: Side::Right,
    };
    render_single_widget(frame, &placement, data);
}

pub(super) fn render_page(
    kind: InfoPageKind,
    data: &InfoWidgetData,
    inner: Rect,
) -> Vec<Line<'static>> {
    match kind {
        InfoPageKind::CompactOnly => render_sections(data, inner, None),
        InfoPageKind::MemoryExpanded => {
            render_sections(data, inner, Some(InfoPageKind::MemoryExpanded))
        }
    }
}

#[cfg(test)]
mod tight_rect_tests {
    use super::tight_rects;
    use ratatui::layout::Rect;

    #[test]
    fn border_hugs_shorter_body() {
        let rect = Rect::new(10, 5, 30, 12);
        let inner = Rect::new(11, 6, 28, 10);
        let (outer, body) = tight_rects(rect, inner, 4);
        assert_eq!(outer, Rect::new(10, 5, 30, 6));
        assert_eq!(body, Rect::new(11, 6, 28, 4));
    }

    #[test]
    fn full_or_overflowing_body_keeps_slot() {
        let rect = Rect::new(0, 0, 30, 12);
        let inner = Rect::new(1, 1, 28, 10);
        assert_eq!(tight_rects(rect, inner, 10), (rect, inner));
        assert_eq!(tight_rects(rect, inner, 25), (rect, inner));
        assert_eq!(tight_rects(rect, inner, 0), (rect, inner));
    }
}
