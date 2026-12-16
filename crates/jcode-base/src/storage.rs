#![cfg_attr(test, allow(clippy::items_after_test_module))]

pub use jcode_storage::*;

use anyhow::Result;
use serde::de::DeserializeOwned;
use std::path::Path;

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    jcode_storage::read_json_with_recovery_handler(path, |event| match event {
        jcode_storage::StorageRecoveryEvent::CorruptPrimary { path, error } => {
            crate::logging::warn(&format!(
                "Corrupt JSON at {}, trying backup: {}",
                path.display(),
                error
            ));
        }
        jcode_storage::StorageRecoveryEvent::RecoveredFromBackup { backup_path } => {
            crate::logging::info(&format!("Recovered from backup: {}", backup_path.display()));
        }
    })
}

#[cfg(any(test, feature = "test-support"))]
use std::sync::{Mutex, MutexGuard, OnceLock};

#[cfg(any(test, feature = "test-support"))]
pub fn test_env_lock() -> &'static Mutex<()> {
    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    ENV_LOCK.get_or_init(|| Mutex::new(()))
}

/// The thread that last took [`lock_test_env`].
#[cfg(any(test, feature = "test-support"))]
static TEST_ENV_LOCK_HOLDER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

#[cfg(any(test, feature = "test-support"))]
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
#[cfg(any(test, feature = "test-support"))]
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

#[cfg(test)]
mod tests;
