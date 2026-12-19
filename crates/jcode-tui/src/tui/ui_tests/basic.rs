// Purpose: Assemble the basic UI regression fragments in one module and import the frame metric and copy badge hooks they share.
// Invariants: Fragments share this module's namespace, so helpers they define must stay unique across all included files.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/image_regions.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/interaction_links.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/redraw_cadence.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/reload_render.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// └── crates/jcode-tui/src/tui/ui_viewport_text.rs
use super::*;
use crate::tui::ui::{
    FlickerFrameSample, FramePerfStats, SlowFrameSample, clear_flicker_frame_history_for_tests,
    clear_slow_frame_history_for_tests, copy_badge_reserved_width, expand_badge_reserved_width,
    idle_donut_reserved_height, pick_copy_badge_line, record_flicker_frame_sample,
    record_slow_frame_sample, reserve_copy_badge_margins, truncate_copy_badge_line_to_width,
    truncate_line_for_copy_badge,
};

include!("basic/reload_render.rs");
include!("basic/frame_flicker.rs");
include!("basic/interaction_links.rs");
include!("basic/body_cache.rs");
include!("basic/image_regions.rs");
include!("basic/input_layout.rs");
include!("basic/idle_animation_partial.rs");
include!("basic/redraw_cadence.rs");
