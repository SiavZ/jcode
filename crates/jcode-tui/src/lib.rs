// Purpose: Expose the application core, terminal UI and offline replay exporters through jcode_tui.
// Invariants: Keep the core re-export available to both internal crate paths and downstream clients.
// Outbound module/file tree:
// crates/jcode-tui/src/lib.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-tui/src/swarm_compose.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/video_export.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/lib.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/capability_coverage.rs
// └── scripts/bench_selfdev_build.sh
#![allow(
    unknown_lints,
    clippy::collapsible_match,
    clippy::manual_checked_ops,
    clippy::unnecessary_sort_by,
    clippy::useless_conversion
)]

//! Presentation layer for jcode (terminal UI + offline replay export).
//!
//! This crate holds the `tui` and `video_export` modules that were extracted
//! out of the monolithic root `jcode` crate so they compile as a separate
//! rustc unit. The application core it builds on (server, agent, provider,
//! auth, session, tool, config, ...) lives in `jcode-app-core` and is
//! re-exported here via `pub use jcode_app_core::*`, so every existing
//! `crate::<module>` path (e.g. `crate::config`, `crate::server`) keeps
//! resolving unchanged across the tui code. The root `jcode` crate (cli + bin)
//! re-exports this crate via `pub use jcode_tui::*`.

// Application core: re-export every `jcode-app-core` module (which itself
// re-exports `jcode-base`) so `crate::<module>` paths resolve here exactly as
// they did before the split.
pub use jcode_app_core::*;

// Presentation layer (kept in this crate).
pub mod swarm_compose;
pub mod tui;
pub mod video_export;
