// Purpose: Promote complete typed drops before command and skill routing.
// Invariants: Let the shared path parser handle remaining paths after owned attachment markers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
use super::*;

/// Terminal emulators normally send file drops as bracketed paste, but some send
/// the path as ordinary key events. Prepare a complete path-only composer before
/// command/skill routing: attach images/videos or resolve quoting for ordinary files.
pub(in crate::tui::app) fn promote_dropped_images(app: &mut App) -> bool {
    super::dropped_files::promote_paths(app, true)
}
