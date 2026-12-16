// Purpose: Classify remote debug commands by their need for a current rendered frame.
// Invariants: Screen and layout captures request a redraw while state queries avoid it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/debug_frames.rs
// └── crates/jcode-tui/src/tui/app/remote.rs
use super::*;

#[test]
fn test_remote_debug_frame_commands_request_a_fresh_draw() {
    for command in [
        "frame",
        "frame-normalized",
        "screen",
        "screen-json",
        "screen-json-normalized",
        "layout",
        "margins",
        "widgets",
        "info-widgets",
        "render-stats",
        "render-order",
        "anomalies",
        "theme",
    ] {
        assert!(
            remote::debug_command_needs_current_frame(command),
            "{command} should capture the current frame"
        );
    }

    for command in ["state", "picker", "memory", "draw-stats", "overlay:on"] {
        assert!(
            !remote::debug_command_needs_current_frame(command),
            "{command} should not force a draw"
        );
    }
}
