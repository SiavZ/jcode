// Purpose: Re-export capture, normalization, comparison and debug overlay functions.
// Invariants: Use the shared capture registry so producers and readers see the same frames.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/visual_debug.rs
// └── crates/jcode-tui-visual-debug/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/visual_debug.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/debug/presentation.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/widgets.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/cells.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-tui/src/tui/app/debug_script/assertions.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
// ├── crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
pub use jcode_tui_visual_debug::{
    FrameCapture, FrameCaptureBuilder, ImageRegionCapture, InfoWidgetCapture, InfoWidgetSummary,
    LayoutCapture, MarginsCapture, MessageCapture, RectCapture, RenderTimingCapture, RenderedText,
    StateSnapshot, VisualDebugMemoryProfile, WidgetPlacementCapture, check_shift_enter_anomaly,
    debug_memory_profile, disable, dump_to_file, enable, frames_equal_normalized, is_enabled,
    latest_frame, latest_frame_json, latest_frame_json_normalized, normalize_frame,
    overlay_enabled, record_frame, set_overlay,
};
