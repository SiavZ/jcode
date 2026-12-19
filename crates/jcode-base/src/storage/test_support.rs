// Purpose: Serialize test home overrides and identify which thread owns the process-wide environment lock.
// Invariants: Mark the process as a test before taking the shared mutex and recover poisoned locks without skipping isolation.
// Outbound module/file tree:
// crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// └── external: dirs [test]
// Inbound consuming file tree:
// crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/applets.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/goal_tests.rs
// ├── crates/jcode-base/src/project_trust_tests.rs
// ├── crates/jcode-base/src/prompt_tests.rs
// ├── crates/jcode-base/src/prompt_tests/agents.rs
// ├── crates/jcode-base/src/prompt_tests/guidance.rs
// ├── crates/jcode-base/src/registry_tests.rs
// ├── crates/jcode-base/src/safety/tests.rs
// ├── crates/jcode-base/src/soft_interrupt_store_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/storage/tests.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo/persistence/tests.rs
// ├── crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/release_history.rs
// └── crates/jcode-tui/src/tui/app/tests/reload_handoff.rs
use std::sync::{Mutex, MutexGuard, OnceLock};

pub fn test_env_lock() -> &'static Mutex<()> {
    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    ENV_LOCK.get_or_init(|| Mutex::new(()))
}

/// The thread that last took [`lock_test_env`].
static TEST_ENV_LOCK_HOLDER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

pub fn lock_test_env() -> MutexGuard<'static, ()> {
    jcode_storage::mark_test_process();
    let guard = test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *TEST_ENV_LOCK_HOLDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(std::thread::current().id());
    guard
}

/// Whether this thread holds [`lock_test_env`], so the process environment
/// (`JCODE_HOME` included) is this thread's own to read.
pub fn test_env_locked_by_current_thread() -> bool {
    let holder = *TEST_ENV_LOCK_HOLDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    holder == Some(std::thread::current().id())
        && matches!(
            test_env_lock().try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
}

/// Mirror storage's OS home even when the test runner redirects HOME.
#[cfg(test)]
pub(crate) fn test_os_home() -> Option<std::path::PathBuf> {
    #[cfg(unix)]
    return jcode_sys::passwd_home_dir(jcode_sys::getuid());
    #[cfg(not(unix))]
    dirs::home_dir()
}
