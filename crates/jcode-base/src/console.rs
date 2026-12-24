// Purpose: Expose the shared ANSI capability check for standard error.
// Invariants: Forward stderr detection to the core console implementation without caching a second decision.
// Outbound module/file tree:
// crates/jcode-base/src/console.rs
// └── crates/jcode-core/src/console.rs
// Inbound consuming file tree:
// crates/jcode-base/src/console.rs
// ├── crates/jcode-base/src/lib.rs
// └── src/cli/terminal/session_crash.rs
pub use jcode_core::console::stderr_supports_ansi;
