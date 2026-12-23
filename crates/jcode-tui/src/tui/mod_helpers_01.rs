// Purpose: Expose single-frame rendering, transcript projection, memory estimates and panel diagnostics.
// Invariants: Apply the application storage projection to session messages and forward dimensions and protocol state unchanged.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/pane_layout.rs
use super::*;

#[cfg(feature = "dev-bins")]
pub fn debug_copy_selection_text_for_bench(range: CopySelectionRange) -> Option<String> {
    ui::copy_selection_text(range)
}

/// Public wrapper to render a single frame (used by benchmarks/tools).
pub fn render_frame(frame: &mut Frame<'_>, state: &dyn TuiState) {
    ui::draw(frame, state);
}

pub fn display_messages_from_session(session: &crate::session::Session) -> Vec<DisplayMessage> {
    let mut messages = jcode_tui_messages::display_messages_from_rendered_messages(
        crate::session::render_messages(session),
    );
    app::compact_display_messages_for_storage(&mut messages);
    messages
}

pub fn side_panel_debug_stats() -> SidePanelDebugStats {
    ui::side_panel_debug_stats()
}

pub fn side_panel_debug_json() -> Option<serde_json::Value> {
    ui::side_panel_debug_json()
}

pub fn pinned_diagram_debug_json() -> Option<serde_json::Value> {
    ui::pinned_diagram_debug_json()
}

pub(crate) fn clear_side_panel_debug_snapshot() {
    ui::clear_side_panel_debug_snapshot();
}

pub fn reset_side_panel_debug_stats() {
    ui::reset_side_panel_debug_stats();
}

pub fn reset_pinned_diagram_debug_snapshot() {
    ui::reset_pinned_diagram_debug_snapshot();
}

pub fn clear_side_panel_render_caches() {
    ui::clear_side_panel_render_caches();
}

pub fn transcript_memory_profile(
    session: &crate::session::Session,
    resident_provider_messages: &[crate::message::Message],
    materialized_provider_messages: &[crate::message::Message],
    provider_view_source: &str,
    display_messages: &[DisplayMessage],
    side_panel: &crate::side_panel::SidePanelSnapshot,
) -> serde_json::Value {
    memory_profile::build_transcript_memory_profile(
        session,
        resident_provider_messages,
        materialized_provider_messages,
        provider_view_source,
        display_messages,
        side_panel,
    )
}

pub fn prewarm_focused_side_panel(
    snapshot: &crate::side_panel::SidePanelSnapshot,
    terminal_width: u16,
    terminal_height: u16,
    ratio_percent: u8,
    has_protocol: bool,
    centered: bool,
) -> bool {
    ui::prewarm_focused_side_panel(
        snapshot,
        terminal_width,
        terminal_height,
        ratio_percent,
        has_protocol,
        centered,
    )
}
