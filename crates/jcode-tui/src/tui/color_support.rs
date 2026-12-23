// Purpose: Expose shared terminal color conversion helpers inside the TUI.
// Invariants: Use the style crate’s color implementation so callers share its terminal capability policy.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/color_support.rs
// └── crates/jcode-tui-style/src/color.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/send_mode_indicator.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/model_suggestions.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_rows.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/profile_sources.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-tui/src/tui/ui_input/command_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_input/live_status.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// └── crates/jcode-tui/src/tui/ui_pinned/draw.rs
pub(crate) use jcode_tui_style::color::*;
