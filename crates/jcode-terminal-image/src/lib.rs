// Purpose: Expose pure image metadata helpers and optional terminal protocol output.
// Invariants: Gate both the display module and its re-exports on the display feature.
// Outbound module/file tree:
// crates/jcode-terminal-image/src/lib.rs
// ├── crates/jcode-terminal-image/src/display.rs
// └── crates/jcode-terminal-image/src/metadata.rs
// Inbound consuming file tree:
// crates/jcode-terminal-image/src/lib.rs
// └── crates/jcode-tui/src/tui/mod.rs
//! Low-level terminal image primitives for jcode.
//!
//! This crate has no dependency on the rest of jcode; it provides:
//! - [`display`]: terminal image rendering (Kitty / iTerm2 / Sixel) with a
//!   graceful no-protocol fallback.
//! - [`metadata`]: small pure helpers for formatting image dimensions, byte
//!   counts, formats, and estimating base64-decoded sizes.
//!
//! `display` is behind the `display` feature so only terminal clients pull in
//! crossterm. The shared runtime uses `metadata` alone.
#![deny(unsafe_code)]

#[cfg(feature = "display")]
pub mod display;
pub mod metadata;

#[cfg(feature = "display")]
pub use display::{ImageDisplayParams, ImageProtocol, display_image};
