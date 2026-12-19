// Purpose: Translate mouse wheel directions to signed remote scroll deltas.
// Invariants: Ignore non-scroll events and preserve the sign convention for both axes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_scroll_delta.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote_scroll_delta.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// └── crates/jcode-tui/src/tui/app/remote/terminal.rs
// Purpose: Map key and mouse events to remote transcript scroll deltas.
use super::*;

pub(super) fn mouse_scroll_delta(mouse: &MouseEvent) -> Option<i32> {
    match mouse.kind {
        MouseEventKind::ScrollUp => Some(-1),
        MouseEventKind::ScrollDown => Some(1),
        MouseEventKind::ScrollLeft => Some(-1),
        MouseEventKind::ScrollRight => Some(1),
        _ => None,
    }
}
