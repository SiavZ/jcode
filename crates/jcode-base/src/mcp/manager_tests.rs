// Purpose: Compile the owned connection regressions in the manager test module.
// Invariants: Keep private manager fixtures in the parent test namespace and compile the suite once.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager_tests.rs
// └── crates/jcode-base/src/mcp/manager_part_01_tests.rs
include!("manager_part_01_tests.rs");
