// Purpose: Draw the pinned diagram with its title, scroll position and fallback text.
// Invariants: An unfocused pane fits the whole diagram.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/debug_snapshot.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/fit_plan.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/sizing.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/tests.rs
// └── crates/jcode-tui/src/tui/ui_layout.rs
use super::{accent_color, clear_area, dim_color, tool_color};
use crate::tui::info_widget;
use ratatui::{prelude::*, widgets::Paragraph};

#[path = "ui_diagram_pane/fit_plan.rs"]
mod fit_plan;
#[cfg(test)]
use fit_plan::plan_pinned_diagram_fit_with_font;
use fit_plan::{PinnedDiagramFitRenderPlan, plan_pinned_diagram_fit};

#[path = "ui_diagram_pane/sizing.rs"]
mod sizing;
pub(crate) use sizing::{
    div_ceil_u32, estimate_pinned_diagram_pane_height, estimate_pinned_diagram_pane_width,
    is_diagram_poor_fit,
};
#[cfg(test)]
pub(crate) use sizing::{
    estimate_pinned_diagram_pane_width_with_font, vcenter_fitted_image_with_font,
};

#[path = "ui_diagram_pane/debug_snapshot.rs"]
mod debug_snapshot;
#[cfg(test)]
pub(crate) use debug_snapshot::debug_probe_pinned_diagram_with_font;
pub use debug_snapshot::{
    PinnedDiagramLiveDebugSnapshot, PinnedDiagramProbeRect, debug_probe_pinned_diagram,
};
use debug_snapshot::{
    PinnedDiagramSnapshotLayout, PinnedDiagramSnapshotView, build_pinned_diagram_live_snapshot,
    clear_pinned_diagram_debug_snapshot, pinned_diagram_render_mode_label,
    with_pinned_diagram_debug_mut,
};
pub(crate) use debug_snapshot::{pinned_diagram_debug_json, reset_pinned_diagram_debug_snapshot};

fn pinned_diagram_content_area_for_title(
    area: Rect,
    pane_position: crate::config::DiagramPanePosition,
) -> Option<Rect> {
    use ratatui::widgets::{Block, Borders};

    match pane_position {
        crate::config::DiagramPanePosition::Side => {
            let inner = Block::default().borders(Borders::LEFT).inner(area);
            if inner.width == 0 || inner.height <= 1 {
                None
            } else {
                Some(Rect {
                    x: inner.x,
                    y: inner.y + 1,
                    width: inner.width,
                    height: inner.height - 1,
                })
            }
        }
        crate::config::DiagramPanePosition::Top => {
            let inner = Block::default().borders(Borders::ALL).inner(area);
            if inner.width == 0 || inner.height == 0 {
                None
            } else {
                Some(inner)
            }
        }
    }
}

pub(crate) fn content_area_preferred_aspect_ratio(area: Rect) -> Option<f32> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let (font_w, font_h) = super::super::mermaid::get_font_size().unwrap_or((8, 16));
    let width_px = area.width as f32 * font_w.max(1) as f32;
    let height_px = area.height as f32 * font_h.max(1) as f32;
    if width_px > 0.0 && height_px > 0.0 {
        Some(width_px / height_px)
    } else {
        None
    }
}

pub(crate) fn pinned_diagram_preferred_aspect_ratio(
    area: Rect,
    pane_position: crate::config::DiagramPanePosition,
) -> Option<f32> {
    pinned_diagram_content_area_for_title(area, pane_position)
        .and_then(content_area_preferred_aspect_ratio)
}

fn planned_pinned_diagram_mode_label(
    diagram: &info_widget::DiagramInfo,
    area: Rect,
    pane_position: crate::config::DiagramPanePosition,
    fit_mode: bool,
    zoom_percent: u8,
) -> String {
    if !fit_mode {
        return "pan".to_string();
    }

    pinned_diagram_content_area_for_title(area, pane_position)
        .map(|inner| plan_pinned_diagram_fit(inner, diagram.width, diagram.height).mode_label())
        .unwrap_or_else(|| pinned_diagram_render_mode_label(fit_mode, zoom_percent))
}

pub(crate) fn diagram_view_uses_fit_mode(
    focused: bool,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u8,
) -> bool {
    !focused || (scroll_x == 0 && scroll_y == 0 && zoom_percent == 100)
}

#[expect(
    clippy::too_many_arguments,
    reason = "pinned diagram rendering needs layout, focus, scroll, zoom, pane placement, and animation state"
)]
pub(crate) fn draw_pinned_diagram(
    frame: &mut Frame,
    diagram: &info_widget::DiagramInfo,
    area: Rect,
    index: usize,
    total: usize,
    focused: bool,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u8,
    pane_position: crate::config::DiagramPanePosition,
    pane_animating: bool,
) {
    use ratatui::widgets::{Block, BorderType, Borders, Wrap};

    if area.width < 5 || area.height < 3 {
        return;
    }

    let border_style = super::right_rail_border_style(focused, accent_color());
    let mut title_parts = vec![Span::styled(" pinned ", Style::default().fg(tool_color()))];
    let fit_mode = diagram_view_uses_fit_mode(focused, scroll_x, scroll_y, zoom_percent);
    if total > 0 {
        title_parts.push(Span::styled(
            format!("{}/{}", index + 1, total),
            Style::default().fg(tool_color()),
        ));
    }
    let planned_mode =
        planned_pinned_diagram_mode_label(diagram, area, pane_position, fit_mode, zoom_percent);
    let mode_label = format!(" {planned_mode} ");
    title_parts.push(Span::styled(
        mode_label,
        Style::default().fg(if focused { accent_color() } else { dim_color() }),
    ));
    if focused || zoom_percent != 100 {
        title_parts.push(Span::styled(
            format!(" zoom {}%", zoom_percent),
            Style::default().fg(if focused { accent_color() } else { dim_color() }),
        ));
    }
    if total > 1 {
        title_parts.push(Span::styled(" Ctrl+←/→", Style::default().fg(dim_color())));
    }
    title_parts.push(Span::styled(
        " Ctrl+H/L focus",
        Style::default().fg(dim_color()),
    ));
    title_parts.push(Span::styled(
        format!(
            " {} hide",
            crate::tui::keybind::diagram_pane_visibility_key_label()
        ),
        Style::default().fg(dim_color()),
    ));

    let poor_fit = is_diagram_poor_fit(diagram, area, pane_position);
    if poor_fit {
        let alt_t = jcode_tui_core::keybind::alt_chord("T");
        let hint = match pane_position {
            crate::config::DiagramPanePosition::Side => format!(" {alt_t} ⇄ top"),
            crate::config::DiagramPanePosition::Top => format!(" {alt_t} ⇄ side"),
        };
        title_parts.push(Span::styled(
            hint,
            Style::default()
                .fg(accent_color())
                .add_modifier(ratatui::style::Modifier::BOLD),
        ));
    }
    if focused {
        title_parts.push(Span::styled(
            " o open",
            Style::default().fg(if poor_fit {
                accent_color()
            } else {
                dim_color()
            }),
        ));
    } else if poor_fit {
        title_parts.push(Span::styled(
            " focus+o open",
            Style::default()
                .fg(accent_color())
                .add_modifier(ratatui::style::Modifier::BOLD),
        ));
    }

    let inner = if pane_position == crate::config::DiagramPanePosition::Side {
        let Some(content_area) =
            super::draw_right_rail_chrome(frame, area, Line::from(title_parts), border_style)
        else {
            return;
        };
        content_area
    } else {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(border_style)
            .title(Line::from(title_parts));

        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    };

    if inner.width > 0 && inner.height > 0 {
        let debug_snapshot = build_pinned_diagram_live_snapshot(
            diagram,
            PinnedDiagramSnapshotLayout {
                area,
                inner,
                index,
                total,
            },
            PinnedDiagramSnapshotView {
                focused,
                scroll_x,
                scroll_y,
                zoom_percent,
            },
        );
        with_pinned_diagram_debug_mut(|debug| {
            debug.live_snapshot = Some(debug_snapshot);
        });

        let mut rendered = 0u16;
        let mermaid_aspect_ratio = content_area_preferred_aspect_ratio(inner);
        super::super::mermaid::with_preferred_aspect_ratio(mermaid_aspect_ratio, || {
            if pane_animating {
                clear_area(frame, inner);
                let placeholder =
                    super::super::mermaid::diagram_placeholder_lines(diagram.width, diagram.height);
                let paragraph = Paragraph::new(placeholder).wrap(Wrap { trim: true });
                frame.render_widget(paragraph, inner);
                rendered = inner.height;
            } else if super::super::mermaid::protocol_type().is_some() {
                if focused && !fit_mode {
                    rendered = super::super::mermaid::render_image_widget_viewport(
                        diagram.hash,
                        inner,
                        frame.buffer_mut(),
                        scroll_x,
                        scroll_y,
                        zoom_percent,
                        false,
                    );
                } else {
                    match plan_pinned_diagram_fit(inner, diagram.width, diagram.height) {
                        PinnedDiagramFitRenderPlan::Contain { area: render_area } => {
                            rendered = super::super::mermaid::render_image_widget_scale(
                                diagram.hash,
                                render_area,
                                frame.buffer_mut(),
                                false,
                            );
                        }
                        PinnedDiagramFitRenderPlan::FillViewport {
                            zoom_percent,
                            scroll_x,
                            scroll_y,
                        } => {
                            rendered = super::super::mermaid::render_image_widget_viewport_precise(
                                diagram.hash,
                                inner,
                                frame.buffer_mut(),
                                scroll_x,
                                scroll_y,
                                zoom_percent,
                                false,
                            );
                        }
                    }
                }
            }
        });

        if rendered > 0 && super::super::mermaid::is_video_export_mode() {
            super::super::mermaid::write_video_export_marker(
                diagram.hash,
                inner,
                frame.buffer_mut(),
            );
        } else if rendered == 0 {
            clear_area(frame, inner);
            let placeholder =
                super::super::mermaid::diagram_placeholder_lines(diagram.width, diagram.height);
            let paragraph = Paragraph::new(placeholder).wrap(Wrap { trim: true });
            frame.render_widget(paragraph, inner);
        }
    } else {
        clear_pinned_diagram_debug_snapshot();
    }
}

#[cfg(test)]
#[path = "ui_diagram_pane/tests.rs"]
mod tests;
