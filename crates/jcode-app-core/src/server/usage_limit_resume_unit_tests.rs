// Purpose: Register quota policy and durable recovery regressions in the resume module test scope.
// Invariants: Keep the included fixtures in the same private scope as the ticket and restoration checks.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_unit_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_part_01_tests.rs
include!("usage_limit_resume_part_01_tests.rs");
