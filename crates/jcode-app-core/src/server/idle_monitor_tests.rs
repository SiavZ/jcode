// Purpose: Check idle monitor startup for shared and temporary servers with headless workers.
// Invariants: Require zero clients and no live headless worker before starting the monitor.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/idle_monitor_tests.rs
// └── crates/jcode-app-core/src/server.rs
use super::idle_monitor_should_start;

#[test]
fn shared_idle_monitor_preserves_live_headless_worker() {
    assert!(!idle_monitor_should_start(0, true));
}

#[test]
fn temporary_idle_monitor_preserves_live_headless_worker() {
    assert!(!idle_monitor_should_start(0, true));
}

#[test]
fn idle_monitor_starts_only_without_clients_or_headless_workers() {
    assert!(idle_monitor_should_start(0, false));
    assert!(!idle_monitor_should_start(1, false));
}
