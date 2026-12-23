// Purpose: Hold a session streaming marker and sleep assertion for an active model response.
// Invariants: Tie both resources to guard lifetime so dropping the guard releases them on all exits.
// Outbound module/file tree:
// crates/jcode-base/src/session/streaming.rs
// ├── crates/jcode-base/src/platform.rs
// └── crates/jcode-base/src/storage.rs
// Inbound consuming file tree:
// crates/jcode-base/src/session/streaming.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-base/src/session.rs
// └── crates/jcode-base/src/session_tests/cases.rs
/// RAII guard that marks a session as actively streaming for its lifetime.
///
/// Wraps the on-disk streaming marker from `jcode-storage` (cleared on every
/// exit path so presence UIs never show a phantom streaming session) and
/// additionally holds a macOS power assertion so the system does not
/// idle-sleep in the middle of a streaming model response.
pub struct StreamingGuard {
    _marker: crate::storage::StreamingGuard,
    #[allow(dead_code)]
    sleep_assertion: crate::platform::PowerAssertion,
}

impl StreamingGuard {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            _marker: crate::storage::StreamingGuard::new(session_id),
            sleep_assertion: crate::platform::PowerAssertion::prevent_user_idle_system_sleep(
                "Jcode streaming model response",
            ),
        }
    }
}
