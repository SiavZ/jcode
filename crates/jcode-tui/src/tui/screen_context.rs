// Purpose: Expose the companion’s local screen metadata stream to the client backend.
// Invariants: Keep desktop observation on the client that owns the display.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/screen_context.rs
// └── crates/jcode-companion/src/screen.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/screen_context.rs
// ├── crates/jcode-tui/src/tui/backend_screen.rs
// └── crates/jcode-tui/src/tui/mod.rs
//! Shared local observer. The daemon never subscribes to its own desktop.
pub(crate) use jcode_companion::screen::run;
