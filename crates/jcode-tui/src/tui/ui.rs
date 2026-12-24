// Purpose: Declare the terminal UI modules, bind the names they share and re-export the drawing, copy and layout calls the app uses.
// Invariants: Hold no drawing code. Children read shared names through this file, and only names the app needs leave crate::tui::ui.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui/click_targets.rs
// ├── crates/jcode-tui/src/tui/ui/copy_queries.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/display_width.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame.rs
// ├── crates/jcode-tui/src/tui/ui/draw_recovery.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui/oauth_links.rs
// ├── crates/jcode-tui/src/tui/ui/output_style.rs
// ├── crates/jcode-tui/src/tui/ui/overflow.rs
// ├── crates/jcode-tui/src/tui/ui/profile.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/replay.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui/selection_highlight.rs
// ├── crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/ui/todo_completion_flash.rs
// ├── crates/jcode-tui/src/tui/ui/url.rs
// ├── crates/jcode-tui/src/tui/ui/visible_copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_agent_footer.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_box.rs
// ├── crates/jcode-tui/src/tui/ui_changelog.rs
// ├── crates/jcode-tui/src/tui/ui_copy_pane_drag.rs
// ├── crates/jcode-tui/src/tui/ui_debug_capture.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_inline.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-tui/src/tui/ui_interactive_state.rs
// ├── crates/jcode-tui/src/tui/ui_layout.rs
// ├── crates/jcode-tui/src/tui/ui_memory.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prompt_animation.rs
// ├── crates/jcode-tui/src/tui/ui_smoothness.rs
// ├── crates/jcode-tui/src/tui/ui_status.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_theme.rs
// ├── crates/jcode-tui/src/tui/ui_todo_changes.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_pinned_todo.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
#![cfg_attr(
    test,
    expect(
        clippy::items_after_test_module,
        clippy::let_and_return,
        clippy::missing_const_for_thread_local,
        clippy::needless_borrow,
        clippy::needless_return,
        clippy::too_many_arguments
    )
)]

#[path = "ui_prompt_animation.rs"]
mod prompt_animation;
use prompt_animation::{
    active_prompt_entry_animation, record_prompt_viewport, update_prompt_entry_animation,
};

#[path = "ui_copy_pane_drag.rs"]
mod copy_pane_drag;
pub(crate) use copy_pane_drag::*;
#[path = "ui_frame_rendering.rs"]
mod frame_rendering;
pub use frame_rendering::draw;
pub(crate) use frame_rendering::link_target_from_screen_with_state;
#[path = "ui/oauth_links.rs"]
mod oauth_links;
pub(crate) use oauth_links::apply_native_oauth_links;

use super::info_widget;
use super::markdown;
use super::ui_diff::{
    DiffLineKind, ParsedDiffLine, collect_diff_lines, diff_add_color, diff_change_counts_for_tool,
    diff_del_color, generate_diff_lines_from_tool_input, tint_span_with_diff_color,
};
use super::visual_debug::{self, FrameCaptureBuilder};
use super::{DisplayMessage, DisplayMessageRoleExt, ProcessingStatus, TuiState};
use crate::message::ToolCall;
use ratatui::{prelude::*, widgets::Paragraph};
use serde::Serialize;
#[cfg(test)]
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
#[cfg(test)]
use unicode_width::UnicodeWidthStr;
#[path = "ui_agent_footer.rs"]
mod agent_footer;
#[path = "ui_animations.rs"]
mod animations;
pub(crate) use animations::{
    idle_animation_debug_json, idle_donut_reserved_height, last_idle_animation_area,
    note_idle_animation_fast_path_blocked, note_idle_animation_full_repaint,
    note_idle_animation_partial_repaint, record_idle_animation_area, render_idle_animation_into,
};
#[path = "ui_box.rs"]
mod box_utils;
#[path = "ui_changelog.rs"]
mod changelog;
#[path = "ui_debug_capture.rs"]
mod debug_capture;
#[path = "ui_diagram_pane.rs"]
mod diagram_pane;
#[path = "ui_file_diff.rs"]
mod file_diff_ui;
#[path = "ui_frame_metrics.rs"]
mod frame_metrics;
#[cfg(test)]
pub(crate) use frame_metrics::body_last_path_for_tests;
#[path = "ui_header.rs"]
pub(crate) mod header;
#[path = "ui_inline_image.rs"]
pub(crate) mod inline_image_ui;
#[path = "ui_inline_interactive.rs"]
mod inline_interactive_ui;
#[path = "ui_inline.rs"]
mod inline_ui;
#[path = "ui_input.rs"]
pub(crate) mod input_ui;
#[path = "ui_interactive_state.rs"]
pub(crate) mod interactive_state;
#[path = "ui_memory_estimates.rs"]
mod memory_estimates;
#[path = "ui_memory.rs"]
mod memory_ui;
#[path = "ui_messages.rs"]
mod messages;
pub(crate) use messages::{
    OAUTH_LOGIN_DETAILS_MARKER, is_collapsed_agent_dm, is_oauth_login_progress_card,
    parse_oauth_sign_in_link, strip_todo_tool_output_headers,
};

/// cfg(test) accessor for tests outside the messages module.
#[cfg(test)]
pub(crate) mod messages_test_hooks {
    pub(crate) use super::messages::todo_payload_counts;
}
#[path = "ui_onboarding.rs"]
mod onboarding;
mod output_style;
#[path = "ui_overlays.rs"]
mod overlays;
#[path = "ui_panel_image_preview.rs"]
pub(crate) mod panel_image_preview;
#[path = "ui_pinned.rs"]
mod pinned_ui;
#[path = "ui_prepare.rs"]
pub(crate) mod prepare;
#[path = "ui_smoothness.rs"]
mod smoothness;
#[path = "ui_todo_changes.rs"]
mod todo_changes;
#[path = "ui_tools.rs"]
pub(crate) mod tools_ui;
#[path = "ui_transitions.rs"]
mod transitions;
#[path = "ui_viewport.rs"]
pub(crate) mod viewport;
#[path = "ui_viewport_pinned_todo.rs"]
mod viewport_pinned_todo;
use crate::tui::mermaid;
#[path = "ui/body_cache.rs"]
mod body_cache_store;
#[path = "ui/click_targets.rs"]
mod click_targets;
#[path = "ui/copy_queries.rs"]
mod copy_queries;
#[path = "ui/copy_snapshots.rs"]
mod copy_snapshots;
#[path = "ui/copy_viewport.rs"]
mod copy_viewport;
#[path = "ui/draw_frame.rs"]
mod draw_frame;
#[path = "ui/full_prep_cache.rs"]
mod full_prep_cache_store;
#[path = "ui/idle_caches.rs"]
mod idle_caches;
#[path = "ui/last_frame.rs"]
mod last_frame;
#[path = "ui/render_metrics.rs"]
mod render_metrics;
#[path = "ui/secondary_render.rs"]
mod secondary_render;
#[cfg(test)]
#[path = "ui/test_render_lock.rs"]
mod test_render_lock;
#[path = "ui/visible_copy_targets.rs"]
mod visible_copy_targets;
#[cfg(test)]
use body_cache_store::{BODY_CACHE_MAX_BYTES, BODY_CACHE_MAX_ENTRIES};
use body_cache_store::{BodyCacheEntry, BodyCacheKey, BodyCacheState, body_cache};
pub(crate) use click_targets::{
    debug_chat_image_regions_json, inline_image_body_target_from_screen,
    inline_image_expand_target_from_screen, link_target_from_screen,
    oauth_login_link_message_from_screen, swarm_expand_target_from_screen,
};
use copy_queries::edge_autoscroll_zone_rows;
pub(crate) use copy_queries::{
    copy_pane_autoscroll_edge_point, copy_pane_first_visible_point, copy_point_from_screen,
    copy_selection_metrics, copy_selection_text, copy_viewport_line_count, copy_viewport_line_text,
    copy_viewport_visible_range, input_byte_offset_for_copy_point, input_pane_line_count,
    input_pane_line_text, side_pane_line_count, side_pane_line_text,
};
#[cfg(test)]
pub(crate) use copy_queries::{
    copy_viewport_point_from_screen, side_pane_point_from_screen, side_pane_visible_range,
};
use copy_snapshots::record_copy_viewport_frame_snapshot;
pub(crate) use copy_snapshots::{
    line_left_margins_for_area, record_chat_overlay_copy_snapshot, record_input_copy_snapshot,
    record_side_pane_snapshot, record_side_pane_snapshot_precomputed,
};
#[cfg(test)]
pub(crate) use copy_snapshots::{
    record_copy_viewport_frame_snapshot_for_test, record_copy_viewport_snapshot,
};
#[cfg(test)]
use copy_viewport::TEST_COPY_VIEWPORT;
pub(crate) use copy_viewport::clear_copy_viewport_snapshot;
#[cfg(not(test))]
use copy_viewport::copy_viewport_state;
use copy_viewport::{
    CopyViewportData, CopyViewportSnapshot, CopyViewportSnapshots, copy_snapshot_for_pane,
    copy_snapshot_slot_mut,
};
use draw_frame::draw_inner;
use full_prep_cache_store::{
    CacheEntryKind, FullPrepCacheKey, FullPrepCacheState, full_prep_cache,
};
#[cfg(test)]
use full_prep_cache_store::{
    FULL_PREP_CACHE_MAX_BYTES, FULL_PREP_CACHE_MAX_ENTRIES, FullPrepCacheEntry,
};
#[cfg(test)]
pub(crate) use idle_caches::idle_render_caches_empty;
pub(crate) use idle_caches::release_idle_render_caches;
pub(super) use idle_caches::{hash_text_for_cache, release_frame_refs_to_body};
pub use last_frame::{LayoutSnapshot, last_layout_snapshot, record_layout_snapshot};
use last_frame::{PROMPT_ENTRY_ANIMATION_MS, PromptViewportAnimation, terminal_clear_start};
#[cfg(test)]
use last_frame::{
    PromptViewportState, TEST_LAST_CHAT_FRAME, TEST_LAST_LAYOUT, TEST_LAST_STATUS_AREA,
    TEST_PROMPT_VIEWPORT_STATE,
};
pub(crate) use last_frame::{
    last_chat_frame, last_status_area, record_status_area, set_last_chat_frame,
};
#[cfg(not(test))]
use last_frame::{
    last_chat_frame_state, last_layout_state, last_status_area_state, prompt_viewport_state,
};
pub(crate) use overlays::clamp_model_status_scroll;
#[cfg(test)]
use render_metrics::TEST_TAIL_FOLLOW_SNAP_PENDING;
use render_metrics::{last_chat_scrollbar_visible, set_last_chat_scrollbar_visible};
pub(crate) use render_metrics::{
    last_chat_viewport_height, request_tail_follow_snap, set_last_chat_viewport_height,
    set_last_diff_pane_effective_scroll, set_last_diff_pane_max_scroll, set_last_max_scroll,
    set_last_resolved_chat_scroll, set_last_total_wrapped_lines, set_pinned_pane_total_lines,
    set_tail_catchup_active, tail_catchup_active, take_tail_follow_snap_request,
};
pub use render_metrics::{
    last_diff_pane_effective_scroll, last_diff_pane_max_scroll, last_max_scroll,
    last_resolved_chat_scroll, last_total_wrapped_lines, pinned_pane_total_lines,
};
use secondary_render::{SECONDARY_FRAME, note_secondary_geometry};
pub(crate) use secondary_render::{
    SecondaryGeometry, secondary_render_active, take_secondary_chat_frame, with_secondary_render,
};
#[cfg(test)]
pub(crate) use test_render_lock::{
    RenderStateTestGuard, clear_test_render_state_for_tests, draw_onboarding_welcome_for_tests,
    render_state_test_lock,
};
use visible_copy_targets::{COPY_BADGE_KEYS, set_visible_copy_targets};
#[cfg(test)]
use visible_copy_targets::{TEST_VISIBLE_COPY_TARGETS, TEST_VISIBLE_EXPAND_EDIT_BADGE_RECT};
pub(crate) use visible_copy_targets::{
    VisibleCopyTarget, set_visible_expand_edit_badge, set_visible_expand_edit_badge_rect,
    visible_copy_target_at, visible_copy_target_for_key, visible_expand_edit_badge,
    visible_expand_edit_badge_at, visible_expand_edit_badge_line,
};
#[cfg(not(test))]
use visible_copy_targets::{visible_copy_targets_state, visible_expand_edit_badge_rect_state};

#[cfg(test)]
pub(crate) use box_utils::truncate_line_to_width;
use box_utils::{
    line_plain_text, render_rounded_box, truncate_line_preserving_suffix_to_width,
    truncate_line_with_ellipsis_to_width,
};
use changelog::get_grouped_changelog;
#[cfg(test)]
use changelog::{ChangelogEntry, group_changelog_entries, parse_changelog_from};
pub use diagram_pane::{
    PinnedDiagramLiveDebugSnapshot, PinnedDiagramProbeRect, debug_probe_pinned_diagram,
};
#[cfg(test)]
use diagram_pane::{
    debug_probe_pinned_diagram_with_font, div_ceil_u32, estimate_pinned_diagram_pane_height,
    estimate_pinned_diagram_pane_width_with_font, is_diagram_poor_fit,
    vcenter_fitted_image_with_font,
};
pub(crate) use diagram_pane::{pinned_diagram_debug_json, reset_pinned_diagram_debug_snapshot};
#[cfg(test)]
use file_diff_ui::{
    FileDiffCacheKey, FileDiffViewCacheEntry, file_content_signature, file_diff_cache,
};
use file_diff_ui::{active_file_diff_context, draw_file_diff_view};
pub(crate) use header::capitalize;
pub(crate) use layout_support::{
    SIDE_PANEL_DISMISSED_HINT, align_if_unset, draw_side_panel_markdown,
    left_aligned_content_inset, side_panel_dismiss_area, side_panel_restore_area,
};
pub(crate) use memory_estimates::{debug_memory_profile, debug_side_panel_memory_profile};
use memory_estimates::{estimate_prepared_chat_frame_bytes, estimate_prepared_messages_bytes};
#[cfg(test)]
use memory_ui::{
    MemoryTileItem, choose_memory_tile_span, parse_memory_display_entries, plan_memory_tile,
};
use memory_ui::{group_into_tiles, render_memory_tiles, split_by_display_width};
use messages::get_cached_message_lines;
#[cfg(test)]
pub(crate) use messages::render_tool_message;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use messages::{
    TodoCardAgent, TodoCardBackgroundTask, compact_swarm_await_summary, render_assistant_message,
    render_background_task_message, render_reasoning_message, render_swarm_message,
    render_system_message, render_usage_message,
};
pub(crate) use output_style::adapt_buffer_for_emoji_preference;
pub use pinned_ui::{
    SidePanelDebugStats, SidePanelMermaidProbe, SidePanelMermaidProbeRect,
    debug_probe_side_panel_mermaid,
};
pub(crate) use pinned_ui::{
    clear_side_panel_debug_snapshot, clear_side_panel_render_caches, prewarm_focused_side_panel,
    reset_side_panel_debug_stats, side_panel_debug_json, side_panel_debug_stats,
};
#[cfg(test)]
use transitions::{extract_line_text, inline_ui_gap_height};
#[cfg(test)]
use viewport::compute_visible_margins;
use viewport::draw_messages;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use viewport::{
    copy_badge_reserved_width, expand_badge_reserved_width, pick_copy_badge_line,
    reserve_copy_badge_margins, truncate_line_for_copy_badge,
    truncate_line_in_place_to_width as truncate_copy_badge_line_to_width,
};
#[path = "ui_layout.rs"]
mod layout_support;
#[path = "ui_status.rs"]
mod status_support;
#[path = "ui_theme.rs"]
mod theme_support;
use super::color_support::rgb;
use layout_support::{
    centered_content_block_width, clear_area, draw_right_rail_chrome,
    left_pad_lines_to_block_width, right_rail_border_style,
};
#[cfg(test)]
pub(crate) use status_support::calculate_input_lines;
use status_support::{
    format_status_for_debug, is_running_stable_release, semver, shorten_model_name,
};
use theme_support::{
    accent_color, activity_indicator, activity_indicator_frame_index, ai_color, ai_text,
    asap_color, blend_color, dim_color, file_link_color, header_icon_color, header_name_color,
    header_session_color, pending_color, prompt_entry_bg_color, prompt_entry_color,
    prompt_entry_shimmer_color, queued_color, rainbow_prompt_color, system_message_color,
    tool_color, user_bg, user_color, user_text,
};

pub(crate) use jcode_tui_markdown::{CopyTargetKind, RawCopyTarget};
pub(crate) use jcode_tui_messages::{
    CopyTarget, EditToolRange, ImageRegion, MessageBoundary, PreparedChatFrame, PreparedMessages,
    PreparedSection, PreparedSectionKind, WrappedLineMap,
};

#[derive(Clone, Debug)]
struct ActiveFileDiffContext {
    edit_index: usize,
    msg_index: usize,
    file_path: String,
    start_line: usize,
    end_line: usize,
    expandable: bool,
}

use frame_metrics::{
    ChatLayoutMetrics, FLICKER_NOTICE_COPY_KEY, begin_frame_resource_sample,
    finalize_frame_metrics, note_body_incremental_reuse, note_chat_layout, note_prep_aspect,
    note_prep_overflow, note_prep_prepare_at, reset_frame_perf_stats,
};
pub(crate) use frame_metrics::{
    DrawCallAttribution, FrameInputAttribution, frame_input_attribution_snapshot,
    key_to_paint_debug_json, note_frame_painted, note_key_event_read, record_draw_call_attribution,
    set_frame_input_attribution, wall_clock_ms,
};
pub(crate) use frame_metrics::{
    changed_cells_wanted, debug_draw_call_history, debug_flicker_frame_history,
    debug_slow_frame_history, recent_flicker_copy_target_for_key, recent_flicker_ui_notice,
};
#[cfg(test)]
pub(crate) use smoothness::frame_from_buffer as smoothness_frame_from_buffer;
pub(crate) use smoothness::{report_json as smoothness_report_json, reset as smoothness_reset};

#[cfg(test)]
pub(crate) use frame_metrics::{
    FlickerFrameSample, FramePerfStats, SlowFrameSample, clear_flicker_frame_history_for_tests,
    clear_slow_frame_history_for_tests, record_flicker_frame_sample, record_slow_frame_sample,
};

#[path = "ui/copy_selection.rs"]
mod copy_selection;
#[path = "ui/display_width.rs"]
mod display_width;
#[path = "ui/draw_recovery.rs"]
mod draw_recovery;
#[path = "ui/profile.rs"]
mod profile;
#[path = "ui/selection_highlight.rs"]
pub(crate) mod selection_highlight;
#[path = "ui/todo_completion_flash.rs"]
pub(crate) mod todo_completion_flash;
#[path = "ui/url.rs"]
mod url_regex_support;
use self::copy_selection::{copy_point_from_snapshot, link_target_from_snapshot};
#[cfg(test)]
use self::display_width::display_col_slice;
use self::display_width::line_display_width;
use self::draw_recovery::render_recovered_panic_frame;
use self::profile::{profile_enabled, record_profile};

/// Conservatively detect overflow without rendering Markdown. This lets a cold
/// reload skip preparing a wide transcript that would immediately be discarded
/// to reserve the scrollbar column. Only count rows the body must emit.
#[path = "ui/overflow.rs"]
mod overflow;
use overflow::transcript_definitely_overflows;
#[path = "ui/native_scrollbar.rs"]
mod native_scrollbar;
#[path = "ui/replay.rs"]
mod replay;
pub(crate) use native_scrollbar::{
    NativeScrollbar, native_scrollbar_visible, render_native_scrollbar, split_native_scrollbar_area,
};
#[cfg(test)]
use native_scrollbar::{native_scrollbar_thumb, native_scrollbar_thumb_color};

#[cfg(test)]
#[path = "ui_tests/mod.rs"]
mod tests;
