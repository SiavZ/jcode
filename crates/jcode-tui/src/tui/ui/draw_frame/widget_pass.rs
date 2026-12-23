// Purpose: Place and draw the info widgets around the transcript, or clear their remembered placement.
// Invariants: Widgets draw after the transcript. Overlap checks run only for a debug capture.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/widget_pass.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui_debug_capture.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;
use crate::tui::ui::debug_capture::{
    build_info_widget_summary, capture_widget_placements, rect_within_bounds, rects_overlap,
    widget_overlaps_content,
};
use crate::tui::visual_debug::InfoWidgetCapture;

/// What one info-widget overlay pass places widgets around.
pub(super) struct WidgetPass<'a> {
    pub(super) area: Rect,
    pub(super) messages_area: Rect,
    pub(super) diagram_area: Option<Rect>,
    pub(super) margins: &'a info_widget::Margins,
    pub(super) widget_data: &'a info_widget::InfoWidgetData,
    pub(super) chat_scrollbar: Option<NativeScrollbar>,
}

/// Draw the info widget overlays. Returns their placements and the render time
/// in milliseconds.
pub(super) fn draw_info_widgets(
    frame: &mut Frame,
    pass: WidgetPass<'_>,
    mut debug_capture: Option<&mut FrameCaptureBuilder>,
) -> (Vec<info_widget::WidgetPlacement>, f32) {
    let WidgetPass {
        area,
        messages_area: widget_bounds,
        diagram_area,
        margins,
        widget_data,
        chat_scrollbar,
    } = pass;
    if let Some(ref mut capture) = debug_capture {
        capture.render_order.push("render_info_widgets".to_string());
    }
    let placements = info_widget::calculate_placements(widget_bounds, margins, widget_data);

    if let Some(ref mut capture) = debug_capture {
        let placement_captures = capture_widget_placements(&placements);
        capture.layout.widget_placements = placement_captures.clone();
        capture.info_widgets = Some(InfoWidgetCapture {
            summary: build_info_widget_summary(widget_data),
            placements: placement_captures,
        });

        // Detect overlaps with used content. Info widgets live inside the
        // messages rectangle by design, so a whole-area overlap check is
        // always true and useless; instead verify each placement still fits
        // within the free margin the layout reported for the rows it covers.
        for placement in &placements {
            if widget_overlaps_content(placement, widget_bounds, margins) {
                capture.anomaly(format!(
                    "Info widget {:?} intrudes into content (rect {:?})",
                    placement.kind, placement.rect
                ));
            }
            if !rect_within_bounds(placement.rect, area) {
                capture.anomaly(format!(
                    "Info widget {:?} out of bounds {:?}",
                    placement.kind, placement.rect
                ));
            }
            if let Some(diagram_area) = diagram_area
                && rects_overlap(placement.rect, diagram_area)
            {
                capture.anomaly(format!(
                    "Info widget {:?} overlaps diagram area",
                    placement.kind
                ));
            }
        }
        for i in 0..placements.len() {
            for j in (i + 1)..placements.len() {
                if rects_overlap(placements[i].rect, placements[j].rect) {
                    capture.anomaly(format!(
                        "Info widgets overlap: {:?} and {:?}",
                        placements[i].kind, placements[j].kind
                    ));
                }
            }
        }
    }

    let widget_start = Instant::now();
    info_widget::render_all(frame, &placements, widget_data);
    // Merge docked widget borders into the shared scrollbar column, then
    // highlight the thumb without erasing horizontal border connections.
    if let Some(scrollbar) = chat_scrollbar
        && placements
            .iter()
            .any(|placement| rects_overlap(placement.rect, scrollbar.area))
    {
        scrollbar.render_thumb_overlay(frame);
    }
    let widget_render_ms = widget_start.elapsed().as_secs_f32() * 1000.0;
    (placements, widget_render_ms)
}

/// Forget the previous frame's widgets when the pass does not run.
pub(super) fn skip_info_widgets(
    widget_data: &info_widget::InfoWidgetData,
    mut debug_capture: Option<&mut FrameCaptureBuilder>,
) {
    // The widget pass did not run (idle donut takeover or no widget data),
    // so nothing from the previous frame is on screen anymore. Clear the
    // remembered placements/anchors so consumers of last-frame state (the
    // swarm strip stand-down, idle fallback facts) do not keep reacting to
    // widgets that are no longer drawn.
    info_widget::note_widget_pass_skipped();
    if let Some(ref mut capture) = debug_capture {
        capture.info_widgets = Some(InfoWidgetCapture {
            summary: build_info_widget_summary(widget_data),
            placements: Vec::new(),
        });
    }
}
