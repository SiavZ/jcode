// Purpose: Compile local and external recall regressions in one test namespace.
// Invariants: Keep home helpers and OpenCode fixtures in scope for the later source scenarios.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_03_tests.rs
// └── crates/jcode-app-core/src/tool/session_search_part_04_tests.rs
include!("session_search_part_01_tests.rs");
include!("session_search_part_02_tests.rs");
include!("session_search_part_03_tests.rs");
include!("session_search_part_04_tests.rs");
