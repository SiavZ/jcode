// Purpose: Expose the shared emoji setting and terminal text conversion helpers.
// Invariants: Limit exports to the five explicit style functions and retain a single emoji preference.
// Outbound module/file tree:
// crates/jcode-base/src/output_style.rs
// └── crates/jcode-core/src/output_style.rs
// Inbound consuming file tree:
// crates/jcode-base/src/output_style.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── src/cli/startup.rs
// ├── src/cli/terminal/session_crash.rs
// ├── src/cli/tui_launch/plain_client.rs
// ├── src/cli/tui_launch/replay_command.rs
// └── src/cli/tui_launch/session_picker.rs
//! Re-exports of the shared output-style helpers (emoji suppression, see #526).
//!
//! Items are re-exported explicitly rather than with a glob so the crate
//! boundary stays visible in the API surface.

pub use jcode_core::output_style::{
    emoji_enabled, replace_emoji_with_ascii, set_emoji_enabled, terminal_text,
    terminal_text_with_emoji,
};
