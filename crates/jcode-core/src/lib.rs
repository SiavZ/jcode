// Purpose: Expose console, environment, filesystem, identity, terminal styling, panic, stdin and stream helpers.
// Invariants: Keep unsafe code outside the core crate and preserve the sys alias for platform operations.
// Outbound module/file tree:
// crates/jcode-core/src/lib.rs
// ├── crates/jcode-core/src/console.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-core/src/fs.rs
// ├── crates/jcode-core/src/git_receipt.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-core/src/notification.rs
// ├── crates/jcode-core/src/output_style.rs
// ├── crates/jcode-core/src/panic_util.rs
// ├── crates/jcode-core/src/stdin_detect.rs
// ├── crates/jcode-core/src/util.rs
// └── crates/jcode-sys/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-core/src/lib.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/repl.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/mobile_push_summary.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-app-core/src/tool/mcp_search_output.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/src/tests/preferences.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-telemetry-core/src/tests/usage_reports.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
#![deny(unsafe_code)]
pub mod console;
pub mod env;
pub mod fs;
pub mod git_receipt;
pub mod id;
pub mod notification;
pub mod output_style;
pub mod panic_util;
pub mod stdin_detect;
pub use jcode_sys as sys;
pub mod util;
