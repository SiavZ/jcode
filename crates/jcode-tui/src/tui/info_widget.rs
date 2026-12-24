// Purpose: Expose widget data, placement, rendering and shared limit bars to the terminal UI.
// Invariants: Keep the existing widget paths and visibility. Register fixtures and graph selection only in test builds.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_graph.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_subgraph.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// └── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/live_chrome_parity_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_telemetry_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_provider_card.rs
// ├── crates/jcode-tui/tests/cloud_widget_api.rs
// ├── src/bin/tui_bench/bench_state.rs
// └── src/bin/tui_bench/tui_state.rs
//!
//! Supports multiple widget types with priority ordering and side preferences.
//! In centered mode, widgets can appear on both left and right margins.
//! In left-aligned mode, widgets only appear on the right margin.

#[path = "info_widget_cache.rs"]
mod cache_render;
#[path = "info_widget_commits.rs"]
mod commits;
#[path = "info_widget_content.rs"]
mod content;
#[path = "info_widget_data.rs"]
mod data;
#[path = "info_widget_dock.rs"]
mod dock;
#[path = "info_widget_edited_paths.rs"]
mod edited_paths;
#[path = "info_widget_frame.rs"]
pub(crate) mod frame;
#[path = "info_widget_git.rs"]
mod git;
#[path = "info_widget_graph.rs"]
mod graph;
#[path = "info_widget_identity.rs"]
mod identity;
#[path = "info_widget_memory_pipeline.rs"]
mod memory_pipeline;
#[path = "info_widget_memory_render.rs"]
mod memory_render;
#[path = "info_widget_memory_utils.rs"]
mod memory_utils;
#[path = "info_widget_model.rs"]
pub(crate) mod model;
#[path = "info_widget_render.rs"]
mod render;
#[path = "info_widget_selection.rs"]
mod selection;
#[path = "info_widget_snapshots.rs"]
mod snapshots;
#[path = "info_widget_state.rs"]
mod state;
#[path = "info_widget_swarm.rs"]
mod swarm;
#[path = "info_widget_swarm_background.rs"]
mod swarm_background;
#[path = "info_widget_swarm_gallery.rs"]
pub(crate) mod swarm_gallery;
#[path = "info_widget_swarm_members.rs"]
mod swarm_members;
#[path = "info_widget_text.rs"]
mod text;
#[path = "info_widget_tips.rs"]
mod tips;
#[path = "info_widget_usage_bars.rs"]
mod usage_bars;
#[path = "info_widget_usage.rs"]
mod usage_render;

pub use super::cloud_git::{DualGitInfo, RepoState};
pub use super::cloud_status::{
    CloudDirectoryEntry, CloudDirectorySnapshot, CloudMachineStats, CloudProbeState,
    CloudStatusInfo,
};
pub use super::info_widget_layout::Margins;
pub use crate::memory_types::{
    InjectedMemoryItem, MemoryActivity, MemoryEvent, MemoryEventKind, MemoryState, PipelineState,
    StepResult, StepStatus,
};
pub(crate) use content::calculate_widget_height;
pub use data::{
    BackgroundInfo, CompactionInfo, InfoWidgetData, MemoryInfo, SwarmInfo, WindowAccount,
};
pub use dock::{dock_height, dock_rect, dock_text_lines, dock_width, render_dock};
pub(crate) use edited_paths::{edited_paths_from_tool_call, resolve_edited_path};
pub(super) use git::changes_section_height;
pub use graph::{GraphEdge, GraphNode, build_graph_topology, graph_node_score};
pub use jcode_tui_mermaid::DiagramInfo;
pub(crate) use memory_utils::is_traceworthy_memory_event;
pub(super) use model::model_info_height;
#[allow(deprecated)]
pub use render::{render, render_all};
pub(crate) use selection::is_overview_mergeable;
pub use selection::{Side, WidgetKind, WidgetPlacement};
pub use snapshots::{
    AmbientWidgetData, AuthMethod, CacheHitInfo, CacheMissAttribution, DirtyFile, GitInfo,
    RecentCommit, UsageInfo, UsageProvider, effective_prompt_tokens,
};
pub(super) use state::calculate_placements_with_reflow;
pub(crate) use state::note_widget_pass_skipped;
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use state::swarm_strip_stands_down_for_dock;
#[allow(deprecated)]
pub use state::{
    apply_settlement, calculate_layout, calculate_placements, is_enabled, toggle_enabled,
};
pub(crate) use tips::occasional_status_tip;
pub(crate) use usage_bars::{
    LimitBar, limit_color as usage_limit_color, render_inline_limit_bar,
    render_labeled_bar as render_usage_limit_bar,
};
pub(super) use usage_render::{compact_usage_rows, startup_usage_lines};

#[cfg(test)]
use super::info_widget_overview::{InfoPageKind, compute_page_layout};
#[cfg(test)]
pub(crate) use cache_render::render_kv_cache_summary_line;
#[cfg(test)]
use cache_render::render_kv_cache_widget;
#[cfg(test)]
use content::{render_compaction_widget, render_sections, render_widget_content};
#[cfg(test)]
pub use dock::set_dock_disabled_for_test;
#[cfg(test)]
use memory_render::{render_memory_compact, render_memory_widget};
#[cfg(test)]
use model::render_model_widget;
#[cfg(test)]
use render::{
    diagram_footer, overview_footer, render_overview_framed, render_page, render_single_widget,
};
#[cfg(test)]
pub(crate) use state::clear_widget_placements_for_tests;
#[cfg(test)]
use swarm::render_swarm_widget;
#[cfg(test)]
use swarm_background::{render_background_compact, render_background_widget};
#[cfg(test)]
use usage_render::{render_usage_compact, render_usage_widget};

#[cfg(test)]
#[path = "info_widget_memory_subgraph.rs"]
mod memory_subgraph;
#[cfg(test)]
use memory_subgraph::select_contextual_subgraph;

#[cfg(test)]
#[path = "info_widget_cloud_reflow_tests.rs"]
mod cloud_reflow_tests;

#[cfg(test)]
#[path = "info_widget_startup_tests.rs"]
mod startup_tests;

#[cfg(test)]
#[path = "info_widget_tests.rs"]
mod tests;
