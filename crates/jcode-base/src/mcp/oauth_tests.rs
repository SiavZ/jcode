// Purpose: Combine the loopback fixtures, validation cases and race regressions in one OAuth test namespace.
// Invariants: Make the shared fixture definitions available to each included case exactly once.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// └── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
include!("oauth_part_01_tests.rs");
include!("oauth_part_02_tests.rs");
include!("oauth_part_03_tests.rs");
include!("oauth_part_04_tests.rs");
include!("oauth_login_race_tests.rs");
