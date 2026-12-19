// Purpose: Expose the Linux push-to-talk listener and background session eligibility check to desktop clients.
// Invariants: Keep Linux input handling platform-gated and independent of the GUI toolkit.
// Outbound module/file tree:
// crates/jcode-voice/src/global.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// └── crates/jcode-voice/src/global/session.rs
// Inbound consuming file tree:
// crates/jcode-voice/src/global.rs
// └── crates/jcode-voice/src/lib.rs
//! Global push-to-talk: the Copilot-key listener and the session check.
//!
//! Shared by Jcode Desktop and `jcode companion`, so voice works whether or
//! not Desktop is open. Both are GPUI-free and never run in the server.

#[cfg(target_os = "linux")]
pub mod hotkey;
pub mod session;
