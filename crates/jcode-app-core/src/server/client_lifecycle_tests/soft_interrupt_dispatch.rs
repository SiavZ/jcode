// Purpose: Check when a soft interrupt may start a new turn.
// Invariants: Start only when all three dispatch blockers are absent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/soft_interrupt_dispatch.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// └── crates/jcode-app-core/src/server/request_watchdog.rs
use super::*;

#[test]
fn soft_interrupt_dispatch_starts_idle_session_and_queues_busy_session() {
    assert!(should_start_idle_soft_interrupt(false, false, false));
    assert!(!should_start_idle_soft_interrupt(true, false, false));
    assert!(!should_start_idle_soft_interrupt(false, true, false));
    assert!(!should_start_idle_soft_interrupt(false, false, true));
}
