// Purpose: Register TUI modules and expose the application, renderer, picker and terminal APIs.
// Invariants: Keep public imports stable and isolate test-only hooks from production builds.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-base/src/generated_image.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-terminal-image/src/lib.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui-workspace/src/workspace_map.rs
// ├── crates/jcode-tui-workspace/src/workspace_map_widget.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/attachment.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_latency.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/focus_carryover.rs
// ├── crates/jcode-tui/src/tui/fuzzy.rs
// ├── crates/jcode-tui/src/tui/herdr.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_settle.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/mod_picker_memory.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/plugin_command.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/reload_notice.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/screen_context.rs
// ├── crates/jcode-tui/src/tui/screenshot.rs
// ├── crates/jcode-tui/src/tui/session_facts.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/terminal_modes.rs
// ├── crates/jcode-tui/src/tui/terminal_setup.rs
// ├── crates/jcode-tui/src/tui/test_harness.rs
// ├── crates/jcode-tui/src/tui/tests.rs
// ├── crates/jcode-tui/src/tui/theme_detect.rs
// ├── crates/jcode-tui/src/tui/tui_text_filter.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── crates/jcode-tui/src/tui/window_visibility.rs
// ├── crates/jcode-tui/src/tui/workspace_client.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote_header_hint.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_retention_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/clear_runtime_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
// ├── crates/jcode-tui/src/tui/app/tests/hotkey_feedback_e2e.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/kv_cache_provider_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/latex_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_session_todo_mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_transcript_scroll_perf.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/recent_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/token_usage_streaming.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_model_picker_hotkeys.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_viewport.rs
// ├── crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/grouped_dm_badge.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/smoothness_benchmark.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/streaming_hash.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/background_rows.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_live_worker_lane_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// └── crates/jcode-tui/src/tui/ui_pinned_selection.rs
#[path = "mod_picker_memory.rs"]
mod picker_memory;

pub mod account_picker;
pub(crate) mod app;
mod attachment;
pub mod jarvis;
pub mod justrust_status;
mod reload_notice;
pub(crate) mod screen_context;
pub mod sync_wait_ratio;

pub mod backend;
mod cloud_git;
mod cloud_latency;
mod cloud_status;
pub(crate) mod color_support;
mod core;
pub(crate) mod dialog;
pub(crate) mod fuzzy;
pub mod herdr;
mod info_widget_cloud;
mod info_widget_cloud_directories;
pub(crate) mod plugin_command;
// Terminal image display + metadata helpers now live in the dependency-free
// `jcode-terminal-image` crate (shared with the `read` tool). Re-exported here
// so existing `crate::tui::image` paths keep working.
pub use jcode_terminal_image::display as image;
#[path = "tui_text_filter.rs"]
mod text_filter;

mod focus_carryover;
pub mod info_widget;
mod info_widget_layout;
mod info_widget_overview;
mod info_widget_settle;
pub mod info_widget_stability;
pub mod keybind;
mod layout_utils;
pub mod login_picker;
pub mod markdown;
mod memory_profile;
pub mod mermaid;
pub mod permissions {
    pub use jcode_tui_permissions::*;
}
mod redraw_schedule;
#[allow(unused_imports)]
pub(crate) use redraw_schedule::{
    REDRAW_DEEP_IDLE, REDRAW_DEEP_IDLE_AFTER, REDRAW_IDLE, REDRAW_PASSIVE_LIVENESS,
    REDRAW_REMOTE_STARTUP, REDRAW_STATIC_STREAM, REDRAW_SWARM_SPINNER,
    current_full_frame_redraw_reason, idle_donut_active, last_full_frame_redraw_reason,
    periodic_redraw_required, periodic_redraw_required_excluding_idle_animation, redraw_interval,
    redraw_interval_with_policy,
};
mod remote_diff;
pub mod screenshot;
pub(crate) mod session_facts;
pub mod session_picker;
mod stream_buffer;
mod terminal_events;
pub mod terminal_setup;
pub mod test_harness;
pub mod theme_detect;
mod ui;
mod ui_diff;
pub mod usage_overlay;
pub mod visual_debug;
pub(crate) mod window_visibility;
pub mod workspace_client;
pub use jcode_tui_workspace::workspace_map;
pub use jcode_tui_workspace::workspace_map_widget;

pub use crate::generated_image::{
    generated_image_side_panel_markdown, generated_image_side_panel_page_id,
    write_generated_image_side_panel_page,
};
pub use app::{App, CloudHandoff, CopyBadgeUiState, ProcessingStatus, ReplayFacts, RunResult};

use crate::message::ToolCall;
use ratatui::prelude::Frame;
use ratatui::text::Line;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) use self::core::DisplayMessageRoleExt;
pub use jcode_tui_core::{
    CopySelectionPane, CopySelectionPoint, CopySelectionRange, CopySelectionStatus,
};
pub use jcode_tui_messages::DisplayMessage;

mod terminal_modes;
pub use terminal_modes::*;
mod render_state;
pub use render_state::*;
mod panel_state;
mod status_rows;
pub use status_rows::*;
mod onboarding_views;
pub use onboarding_views::*;
mod inline_picker;
pub use inline_picker::*;
mod connection;
pub use connection::*;
#[path = "mod_helpers_01.rs"]
mod render_api;
pub use render_api::*;

#[path = "cache_diagnostics.rs"]
mod cache_diagnostics;
#[cfg(test)]
use cache_diagnostics::cache_expected_warm;
pub(crate) use cache_diagnostics::detect_kv_cache_problem;

pub use ui::inline_image_ui::ImageExpandLevel;
pub use ui::{
    PinnedDiagramLiveDebugSnapshot, PinnedDiagramProbeRect, SidePanelDebugStats,
    SidePanelMermaidProbe, SidePanelMermaidProbeRect, debug_probe_pinned_diagram,
    debug_probe_side_panel_mermaid,
};

#[cfg(test)]
mod tests;
