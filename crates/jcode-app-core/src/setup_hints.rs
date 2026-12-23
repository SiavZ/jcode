// Purpose: Expose setup hints through the application crate.
// Invariants: Keep the shared setup crate as the sole implementation.
// Outbound module/file tree:
// crates/jcode-app-core/src/setup_hints.rs
// └── crates/jcode-setup-hints/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/help.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// └── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
pub use jcode_setup_hints::*;
