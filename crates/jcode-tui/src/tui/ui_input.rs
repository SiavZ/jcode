// Purpose: Declare the composer, notification and status modules and expose what the frame renderer and app call.
// Invariants: Only explicit re-exports leave this module, so callers keep the paths they had before the split.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/send_mode_indicator.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_input/batch_progress.rs
// ├── crates/jcode-tui/src/tui/ui_input/batch_progress_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/command_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_input/command_suggestions.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/cursor_movement.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_input/live_status.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_status.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input/serverless_badge.rs
// ├── crates/jcode-tui/src/tui/ui_input/status_labels.rs
// ├── crates/jcode-tui/src/tui/ui_input/status_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/voice_preview.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input_suggestion_geometry.rs
// └── external: ratatui [runtime]
#[path = "ui_input/batch_progress.rs"]
mod batch_progress;
#[path = "ui_input/command_overlays.rs"]
mod command_overlays;
#[path = "ui_input/command_suggestions.rs"]
mod command_suggestions;
#[path = "ui_input/composer_metrics.rs"]
mod composer_metrics;
#[path = "ui_input/composer_mode.rs"]
mod composer_mode;
#[path = "ui_input/composer_rendering.rs"]
mod composer_rendering;
#[path = "ui_input/cursor_movement.rs"]
mod cursor_movement;
#[path = "ui_input/input_wrapping.rs"]
mod input_wrapping;
#[path = "ui_input/live_status.rs"]
mod live_status;
#[path = "ui_input/notification_area.rs"]
mod notification_area;
#[path = "ui_input/notification_spans.rs"]
mod notification_spans;
#[path = "ui_input/overscroll_facts.rs"]
mod overscroll_facts;
#[path = "ui_input/overscroll_layout.rs"]
mod overscroll_layout;
#[path = "ui_input/overscroll_status.rs"]
mod overscroll_status;
#[path = "ui_input/queued_messages.rs"]
mod queued_messages;
#[path = "send_mode_indicator.rs"]
mod send_mode_indicator;
#[path = "ui_input/serverless_badge.rs"]
mod serverless_badge;
#[path = "ui_input/status_labels.rs"]
mod status_labels;
#[path = "ui_input_status_rendering.rs"]
mod status_rendering;
#[path = "ui_input_suggestion_geometry.rs"]
mod suggestion_geometry;
/// Ghost text for the live voice transcript: italic and dim while
/// recording, accent colored while the final pass runs.
#[path = "ui_input/voice_preview.rs"]
mod voice_preview;

pub(super) use command_overlays::{
    draw_command_suggestions_overlay, draw_prompt_history_search_overlay,
};
#[cfg(test)]
pub(crate) use composer_metrics::input_prompt_len;
pub(crate) use composer_metrics::{composer_line_width, next_input_prompt_number};
pub(super) use composer_metrics::{input_hint_line_height, wrapped_input_line_count};
pub(super) use composer_rendering::{composer_text_hint, draw_input};
pub(crate) use cursor_movement::{input_cursor_pos_from_screen, visual_line_move};
#[cfg(test)]
pub(crate) use input_wrapping::{draw_preview_input, wrap_input_text};
pub(super) use live_status::live_processing_status_line;
pub(crate) use notification_area::openai_reset_status_hint;
pub(super) use notification_area::{draw_notification, notification_height};
#[cfg(test)]
pub(super) use notification_spans::build_notification_spans;
pub(super) use overscroll_status::draw_overscroll_status;
#[cfg(test)]
pub(crate) use overscroll_status::{preview_overscroll_line, preview_overscroll_line_for_host};
#[cfg(test)]
pub(super) use queued_messages::draw_queued;
pub(super) use queued_messages::{
    draw_queued_aligned, pending_prompt_count, pending_queue_preview,
};
pub(super) use status_rendering::{draw_status, last_response_age_for_footer};

pub(crate) use command_overlays::{brighten_command_color, dim_command_color};

// Names the glob-importing children below this module resolve through it.
use super::{TuiState, asap_color, dim_color, queued_color};
use crate::tui::app;
use crate::tui::color_support::rgb;
use command_overlays::command_suggestion_needle;
use composer_mode::{composer_mode, shell_mode_color};
use overscroll_layout::overscroll_truncate_label;
use ratatui::{prelude::*, style::Modifier, widgets::Paragraph};
use suggestion_geometry::command_suggestion_window_start;

#[cfg(test)]
use super::ai_color;
#[cfg(test)]
use crate::message::ConnectionPhase;
#[cfg(test)]
use batch_progress::append_batch_progress_spans;
#[cfg(test)]
use composer_mode::{ComposerMode, shell_mode_hint};
#[cfg(test)]
use input_wrapping::{
    wrap_input_segments, wrap_input_text_with_ghost, wrap_input_text_with_images,
};
#[cfg(test)]
use live_status::{
    push_queued_suffix, running_tool_header_spans, status_with_background_tasks,
    streaming_status_spans,
};
#[cfg(test)]
use notification_area::caption_line;
#[cfg(test)]
use notification_spans::normalize_repaint_sensitive_notice_text;
#[cfg(test)]
use overscroll_facts::{
    overscroll_account_remaining, overscroll_context_percentage, overscroll_cost,
    overscroll_directory_transition, overscroll_format_tokens, overscroll_provider_display,
    overscroll_short_reasoning,
};
#[cfg(test)]
use overscroll_layout::{OverscrollFacts, overscroll_fit_facts};
#[cfg(test)]
use status_labels::{
    collect_transport_context_labels, connection_phase_label, display_connection_type,
    normalize_status_detail, occasional_session_history_warning, streaming_liveness_label,
};
#[cfg(test)]
use suggestion_geometry::command_suggestions_overlay_rect;
#[cfg(test)]
use voice_preview::voice_waveform_line;
#[cfg(test)]
#[path = "ui_input/batch_progress_tests.rs"]
mod batch_progress_tests;
#[cfg(test)]
#[path = "ui_input/composer_tests.rs"]
mod composer_tests;
#[cfg(test)]
#[path = "ui_input/notification_tests.rs"]
mod notification_tests;
#[cfg(test)]
#[path = "ui_input/overscroll_tests.rs"]
mod overscroll_tests;
#[cfg(test)]
#[path = "ui_input/status_tests.rs"]
mod tests;
