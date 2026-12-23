// Purpose: Fill the visual debug capture of a frame and log frames that took 250 ms or more.
// Invariants: Read app state only. A secondary render is captured but not published.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui-visual-debug/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_status.rs
// └── external: std [runtime]
use super::*;
use crate::tui::visual_debug::{ImageRegionCapture, MarginsCapture, MessageCapture};

/// Record the transcript image regions of this frame.
pub(super) fn capture_image_regions(
    capture: &mut FrameCaptureBuilder,
    prepared: &PreparedChatFrame,
) {
    capture.image_regions = prepared
        .image_regions
        .iter()
        .map(|region| ImageRegionCapture {
            hash: format!("{:016x}", region.hash),
            abs_line_idx: region.abs_line_idx,
            height: region.height,
        })
        .collect();
}

/// Record the app state and a text preview of the rendered content.
pub(super) fn capture_app_state(
    capture: &mut FrameCaptureBuilder,
    app: &dyn TuiState,
    panes: &PaneLayout,
    pending_count: usize,
) {
    let PaneLayout {
        diagram_mode,
        diagram_count,
        selected_index,
        diagram_focus,
        diagram_scroll_x,
        diagram_scroll_y,
        ..
    } = *panes;
    // Capture state snapshot
    capture.state.is_processing = app.is_processing();
    capture.state.input_len = app.input().len();
    capture.state.input_preview = app.input().chars().take(100).collect();
    capture.state.cursor_pos = app.cursor_pos();
    capture.state.scroll_offset = app.scroll_offset();
    capture.state.queued_count = pending_count;
    capture.state.message_count = app.display_messages().len();
    capture.state.streaming_text_len = app.streaming_text().len();
    capture.state.has_suggestions = !app.command_suggestions().is_empty();
    capture.state.status = format!("{:?}", app.status());
    capture.state.diagram_mode = Some(format!("{:?}", diagram_mode));
    capture.state.diagram_focus = diagram_focus;
    capture.state.diagram_index = selected_index;
    capture.state.diagram_count = diagram_count;
    capture.state.diagram_scroll_x = diagram_scroll_x;
    capture.state.diagram_scroll_y = diagram_scroll_y;
    capture.state.diagram_pane_ratio = app.diagram_pane_ratio();
    capture.state.diagram_pane_enabled = app.diagram_pane_enabled();
    capture.state.diagram_pane_position = Some(format!("{:?}", app.diagram_pane_position()));
    capture.state.diagram_zoom = app.diagram_zoom();

    // Capture rendered content
    // Queued messages
    capture.rendered_text.queued_messages = input_ui::pending_queue_preview(app);

    // Recent display messages (last 5 for context)
    capture.rendered_text.recent_messages = app
        .display_messages()
        .iter()
        .rev()
        .take(5)
        .map(|m| MessageCapture {
            role: m.role.clone(),
            content_preview: m.content.chars().take(200).collect(),
            content_len: m.content.len(),
        })
        .collect();

    // Streaming text preview
    let streaming = app.streaming_text();
    if !streaming.is_empty() {
        capture.rendered_text.streaming_text_preview = streaming.chars().take(500).collect();
    }

    // Status line content
    capture.rendered_text.status_line = format_status_for_debug(app);
}

/// Log the phase breakdown of a frame that took 250ms or more.
pub(super) fn log_slow_frame(
    frame_elapsed: Duration,
    prep_elapsed: Duration,
    messages_draw: Duration,
    chrome_elapsed: Duration,
    widget_data_elapsed: Duration,
    widget_render_ms: Option<f32>,
) {
    if frame_elapsed >= Duration::from_millis(250) {
        crate::logging::warn(&format!(
            "TUI_RENDER_PHASES prepare={}ms messages={}ms chrome={}ms widget_data={}ms widget_render={}ms final={}ms total={}ms",
            prep_elapsed.as_millis(),
            messages_draw.as_millis(),
            chrome_elapsed.as_millis(),
            widget_data_elapsed.as_millis(),
            widget_render_ms.unwrap_or_default(),
            frame_elapsed
                .saturating_sub(prep_elapsed)
                .saturating_sub(messages_draw)
                .saturating_sub(chrome_elapsed)
                .saturating_sub(widget_data_elapsed)
                .saturating_sub(Duration::from_secs_f32(
                    widget_render_ms.unwrap_or_default() / 1000.0,
                ))
                .as_millis(),
            frame_elapsed.as_millis(),
        ));
    }
}

/// Finish the debug capture and publish it unless this is a secondary render.
pub(super) fn record_frame_capture(
    mut capture: FrameCaptureBuilder,
    render_timing: RenderTimingCapture,
) {
    capture.render_timing = Some(render_timing);
    capture.mermaid = crate::tui::mermaid::debug_stats_json();
    capture.side_panel = crate::tui::side_panel_debug_json();
    capture.markdown = crate::tui::markdown::debug_stats_json();
    capture.theme = overlays::debug_palette_json();
    if !secondary_render_active() {
        visual_debug::record_frame(capture.build());
    }
}

pub(super) fn capture_margins(capture: &mut FrameCaptureBuilder, margins: &info_widget::Margins) {
    capture.layout.margins = Some(MarginsCapture {
        left_widths: margins.left_widths.clone(),
        right_widths: margins.right_widths.clone(),
        centered: margins.centered,
        content_start_row: margins.content_start_row,
    });
}
