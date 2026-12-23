// Purpose: Assemble fork, notification, rename and bookmark regressions in one test namespace.
// Invariants: Retain the shared mock providers and home guard for the later included cases.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_actions_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_03_tests.rs
// └── crates/jcode-app-core/src/server/client_actions_part_04_tests.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

include!("client_actions_part_01_tests.rs");
include!("client_actions_part_02_tests.rs");
include!("client_actions_part_03_tests.rs");
include!("client_actions_part_04_tests.rs");
