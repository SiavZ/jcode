// Purpose: Expose the desktop companion server, lid override and screen feed to clients.
// Invariants: Compile the Jarvis launcher, target lookup and global voice worker only for Linux.
// Outbound module/file tree:
// crates/jcode-companion/src/lib.rs
// ├── crates/jcode-companion/src/jarvis_launch.rs
// ├── crates/jcode-companion/src/jarvis_target.rs
// ├── crates/jcode-companion/src/lid_override.rs
// ├── crates/jcode-companion/src/screen.rs
// ├── crates/jcode-companion/src/server.rs
// └── crates/jcode-companion/src/voice.rs
// Inbound consuming file tree:
// crates/jcode-companion/src/lib.rs
// └── src/cli/commands/live_session.rs
#![deny(unsafe_code)]
//! `jcode companion`: the per-login helper for desktop-only effects.
//!
//! The harness server and agent runtime stay free of screens, keyboards,
//! microphones and lids. This process runs as the user, inside their graphical
//! session, and handles those on request over a local socket
//! ([`jcode_base::companion_client`]):
//!
//! * `open` / `reveal`: URLs and files with the desktop's own tools.
//! * `spawn_terminal`: new terminal windows in the user's session.
//! * `power_activity`: the macOS/Windows lid-close override while agents work.
//! * global voice: the Copilot-key push-to-talk listener (Linux), so voice
//!   reaches a focused Jcode CLI even when Jcode Desktop is not open.
//! * browser bridge: periodic auto-update, off the browser tool's hot path.
//!
//! Test with `justrust test -p jcode-companion`.

#[cfg(target_os = "linux")]
mod jarvis_launch;
#[cfg(target_os = "linux")]
mod jarvis_target;
pub mod lid_override;
pub mod screen;
mod server;
#[cfg(target_os = "linux")]
mod voice;

pub use server::{Companion, CompanionOptions, run};
