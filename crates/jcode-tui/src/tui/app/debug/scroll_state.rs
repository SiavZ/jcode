// Purpose: Save and restore the active transcript, panel, scroll and diagram state around benchmark runs.
// Invariants: Restore the captured stream and side panel through their normal application paths.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// └── crates/jcode-tui/src/tui/app/debug_bench.rs
use super::*;

#[derive(Clone)]
pub(in crate::tui::app) struct ScrollTestState {
    display_messages: Vec<DisplayMessage>,
    display_messages_version: u64,
    side_panel: crate::side_panel::SidePanelSnapshot,
    scroll_offset: usize,
    auto_scroll_paused: bool,
    diff_mode: crate::config::DiffDisplayMode,
    diff_pane_scroll: usize,
    diff_pane_scroll_x: i32,
    side_panel_image_zoom_percent: u8,
    diff_pane_focus: bool,
    diff_pane_auto_scroll: bool,
    is_processing: bool,
    streaming_text: String,
    queued_messages: Vec<String>,
    queued_message_images: Vec<(String, String)>,
    interleave_message: Option<String>,
    pending_soft_interrupts: Vec<String>,
    input: String,
    cursor_pos: usize,
    status: ProcessingStatus,
    processing_started: Option<Instant>,
    status_notice: Option<(String, Instant)>,
    diagram_mode: crate::config::DiagramDisplayMode,
    diagram_focus: bool,
    diagram_index: usize,
    diagram_scroll_x: i32,
    diagram_scroll_y: i32,
    diagram_pane_ratio: u8,
    diagram_pane_ratio_from: u8,
    diagram_pane_ratio_target: u8,
    diagram_pane_anim_start: Option<Instant>,
    diagram_pane_enabled: bool,
    diagram_pane_position: crate::config::DiagramPanePosition,
    diagram_zoom: u8,
}

impl ScrollTestState {
    pub(super) fn capture(app: &App) -> Self {
        Self {
            display_messages: app.display_messages.clone(),
            display_messages_version: app.display_messages_version,
            side_panel: app.side_panel.clone(),
            scroll_offset: app.scroll_offset,
            auto_scroll_paused: app.auto_scroll_paused,
            diff_mode: app.diff_mode,
            diff_pane_scroll: app.diff_pane_scroll,
            diff_pane_scroll_x: app.diff_pane_scroll_x,
            side_panel_image_zoom_percent: app.side_panel_image_zoom_percent,
            diff_pane_focus: app.diff_pane_focus,
            diff_pane_auto_scroll: app.diff_pane_auto_scroll,
            is_processing: app.is_processing,
            streaming_text: app.streaming.streaming_text.clone(),
            queued_messages: app.queued_messages.clone(),
            queued_message_images: app.queued_message_images.clone(),
            interleave_message: app.interleave_message.clone(),
            pending_soft_interrupts: app.pending_soft_interrupts.clone(),
            input: app.input.clone(),
            cursor_pos: app.cursor_pos,
            status: app.status.clone(),
            processing_started: app.processing_started,
            status_notice: app.status_notice.clone(),
            diagram_mode: app.diagram_mode,
            diagram_focus: app.diagram_focus,
            diagram_index: app.diagram_index,
            diagram_scroll_x: app.diagram_scroll_x,
            diagram_scroll_y: app.diagram_scroll_y,
            diagram_pane_ratio: app.diagram_pane_ratio,
            diagram_pane_ratio_from: app.diagram_pane_ratio_from,
            diagram_pane_ratio_target: app.diagram_pane_ratio_target,
            diagram_pane_anim_start: app.diagram_pane_anim_start,
            diagram_pane_enabled: app.diagram_pane_enabled,
            diagram_pane_position: app.diagram_pane_position,
            diagram_zoom: app.diagram_zoom,
        }
    }

    pub(super) fn restore(self, app: &mut App) {
        app.display_messages = self.display_messages;
        app.display_messages_version = self.display_messages_version;
        app.apply_side_panel_snapshot(self.side_panel);
        app.scroll_offset = self.scroll_offset;
        app.auto_scroll_paused = self.auto_scroll_paused;
        app.diff_mode = self.diff_mode;
        app.diff_pane_scroll = self.diff_pane_scroll;
        app.diff_pane_scroll_x = self.diff_pane_scroll_x;
        app.side_panel_image_zoom_percent = self.side_panel_image_zoom_percent;
        app.diff_pane_focus = self.diff_pane_focus;
        app.diff_pane_auto_scroll = self.diff_pane_auto_scroll;
        app.is_processing = self.is_processing;
        app.replace_streaming_text(self.streaming_text);
        app.queued_messages = self.queued_messages;
        app.queued_message_images = self.queued_message_images;
        app.interleave_message = self.interleave_message;
        app.pending_soft_interrupts = self.pending_soft_interrupts;
        app.input = self.input;
        app.cursor_pos = self.cursor_pos;
        app.status = self.status;
        app.processing_started = self.processing_started;
        app.status_notice = self.status_notice;
        app.diagram_mode = self.diagram_mode;
        app.diagram_focus = self.diagram_focus;
        app.diagram_index = self.diagram_index;
        app.diagram_scroll_x = self.diagram_scroll_x;
        app.diagram_scroll_y = self.diagram_scroll_y;
        app.diagram_pane_ratio = self.diagram_pane_ratio;
        app.diagram_pane_ratio_from = self.diagram_pane_ratio_from;
        app.diagram_pane_ratio_target = self.diagram_pane_ratio_target;
        app.diagram_pane_anim_start = self.diagram_pane_anim_start;
        app.diagram_pane_enabled = self.diagram_pane_enabled;
        app.diagram_pane_position = self.diagram_pane_position;
        app.diagram_zoom = self.diagram_zoom;
    }
}
