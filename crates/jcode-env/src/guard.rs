// Purpose: Capture an overlay-visible variable before a scoped change and restore it on drop.
// Invariants: Capture the visible OS value before setting or removing the key. Restore absence by masking the key.
// Outbound module/file tree:
// crates/jcode-env/src/guard.rs
// ├── crates/jcode-env/src/overlay.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/guard.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/tests.rs
// └── crates/jcode-tui/src/tui/app/replay_snapshot_tests/dashboard_refresh.rs
use super::overlay::{remove_var, set_var, var_os};
use std::ffi::{OsStr, OsString};

/// Restores a variable's previous overlay-visible value on drop.
#[must_use]
pub struct EnvVarGuard {
    key: OsString,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    pub fn set<K: AsRef<OsStr>, V: AsRef<OsStr>>(key: K, value: V) -> Self {
        let guard = Self::capture(key);
        set_var(&guard.key, value);
        guard
    }

    pub fn remove<K: AsRef<OsStr>>(key: K) -> Self {
        let guard = Self::capture(key);
        remove_var(&guard.key);
        guard
    }

    pub fn capture<K: AsRef<OsStr>>(key: K) -> Self {
        let key = key.as_ref().to_os_string();
        let previous = var_os(&key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => set_var(&self.key, value),
            None => remove_var(&self.key),
        }
    }
}
