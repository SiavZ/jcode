// Purpose: Assemble viewport and cache regressions and share the global statistics test lock.
// Invariants: Use the same image lock for tests that inspect process-wide renderer counters.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_01.rs
// └── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
include!("mermaid_tests/part_01.rs");
include!("mermaid_tests/part_02.rs");

/// Serialize tests that render diagrams and assert on the global
/// `MermaidDebugStats` (`last_*` fields and counters), which concurrent
/// renders in sibling tests would otherwise clobber.
fn render_stats_test_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::IMAGE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[path = "mermaid_tests/layout.rs"]
mod layout;
