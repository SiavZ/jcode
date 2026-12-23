// Purpose: Compare live task completion and reload marker age when classifying a disconnect.
// Invariants: A finished task overrides stale busy state and a recent reload protects a running turn from crash classification.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_disconnect_policy_tests.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::{DisconnectDisposition, disconnect_disposition, disconnected_while_processing};

#[test]
fn idle_disconnect_is_closed() {
    assert_eq!(disconnect_disposition(false), DisconnectDisposition::Closed);
}

#[tokio::test]
async fn completed_task_overrides_stale_processing_flag() {
    let task = tokio::spawn(async {});
    while !task.is_finished() {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        disconnect_disposition(disconnected_while_processing(true, Some(&task))),
        DisconnectDisposition::Closed
    );
}

#[tokio::test]
async fn unfinished_task_is_processing_even_without_cached_flag() {
    let task = tokio::spawn(std::future::pending::<()>());
    assert!(disconnected_while_processing(false, Some(&task)));
    task.abort();
    assert!(disconnected_while_processing(true, None));
    assert!(!disconnected_while_processing(false, None));
}

#[test]
fn running_disconnect_without_reload_is_crash() {
    let _guard = crate::storage::lock_test_env();
    crate::server::clear_reload_marker();
    assert_eq!(disconnect_disposition(true), DisconnectDisposition::Crashed);
}

#[test]
fn running_disconnect_during_reload_is_expected() {
    let _guard = crate::storage::lock_test_env();
    let runtime = tempfile::TempDir::new().expect("create runtime dir");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    crate::server::clear_reload_marker();
    crate::server::write_reload_state(
        "test-request",
        "test-hash",
        crate::server::ReloadPhase::Starting,
        None,
    );
    assert_eq!(
        disconnect_disposition(true),
        DisconnectDisposition::Reloading
    );
    assert_eq!(disconnect_disposition(false), DisconnectDisposition::Closed);
    crate::server::clear_reload_marker();
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}

#[test]
fn running_disconnect_during_recent_socket_ready_reload_is_expected() {
    let _guard = crate::storage::lock_test_env();
    let runtime = tempfile::TempDir::new().expect("create runtime dir");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    crate::server::clear_reload_marker();
    crate::server::write_reload_state(
        "test-request",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        None,
    );
    assert_eq!(
        disconnect_disposition(true),
        DisconnectDisposition::Reloading
    );
    crate::server::clear_reload_marker();
    crate::env::remove_var("JCODE_RUNTIME_DIR");
}
