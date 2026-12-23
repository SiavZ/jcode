// Purpose: Expose process stdin wait detection under the base module path.
// Invariants: Preserve the core StdinState and platform-specific probe behavior.
// Outbound module/file tree:
// crates/jcode-base/src/stdin_detect.rs
// └── crates/jcode-core/src/stdin_detect.rs
// Inbound consuming file tree:
// crates/jcode-base/src/stdin_detect.rs
// ├── crates/jcode-app-core/src/stdin_detect_tests.rs
// └── crates/jcode-base/src/lib.rs
pub use jcode_core::stdin_detect::*;
