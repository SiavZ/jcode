// Purpose: Compare processing state and elapsed time before and after the split launch timeout.
// Invariants: A pending launch briefly shows Sending and expiry returns the UI to idle without a timer.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: std [test]
use super::*;

#[test]
fn test_pending_split_launch_shows_processing_status_in_ui() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.pending_split_started_at = Some(Instant::now());

    assert!(app.is_processing());
    assert!(crate::tui::TuiState::is_processing(&app));
    assert!(matches!(
        crate::tui::TuiState::status(&app),
        ProcessingStatus::Sending
    ));
    assert!(crate::tui::TuiState::elapsed(&app).is_some());
}

#[test]
fn test_expired_pending_split_launch_no_longer_shows_processing_status() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.pending_split_started_at = Some(Instant::now() - Duration::from_millis(400));

    assert!(!app.is_processing());
    assert!(!crate::tui::TuiState::is_processing(&app));
    assert!(matches!(
        crate::tui::TuiState::status(&app),
        ProcessingStatus::Idle
    ));
    assert!(crate::tui::TuiState::elapsed(&app).is_none());
}
