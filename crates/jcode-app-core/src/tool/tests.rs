// Purpose: Collect registry regression tests and their shared mock provider in one test module.
// Invariants: Retain the order and shared scope of the five existing include files and the test-only lint setting.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/tests.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-app-core/src/tool/tests_part_02.rs
// ├── crates/jcode-app-core/src/tool/tests_part_03.rs
// ├── crates/jcode-app-core/src/tool/tests_part_04.rs
// └── crates/jcode-app-core/src/tool/tests_part_05.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

include!("tests_part_01.rs");
include!("tests_part_02.rs");
include!("tests_part_03.rs");
include!("tests_part_04.rs");
include!("tests_part_05.rs");
