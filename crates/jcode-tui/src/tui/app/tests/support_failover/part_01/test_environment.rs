// Purpose: Initialize scratch storage, scope environment overrides and reset test UI caches.
// Invariants: Avoid relocking the environment mutex, limit ambient file cleanup to the shared home and restore unknown variables on unwind.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/subscription_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
use super::*;

/// Point `JCODE_HOME` at a per-process scratch directory if nothing set one.
///
/// This runs from `create_test_app`, so roughly 570 tests call it, and it
/// mutates a process-global that Rust's parallel test threads all share. Tests
/// that scope their own `JCODE_HOME` restore it by *removing* the variable, so
/// without serialization this function would observe the gap and repoint
/// `JCODE_HOME` at the shared scratch home while that test was still running.
/// That is the race behind jcode-tui's intermittent failures in unrelated
/// ambient, header, and model-picker tests, which all read files under
/// `JCODE_HOME` mid-assertion.
///
/// Taking the same lock those tests use makes the check-then-set atomic with
/// respect to them. The lock is released on return, which is correct: it only
/// needs to cover this read-modify-write, not the caller's whole test.
///
/// The lock is acquired with `try_lock`, never blocking: tests like
/// `with_temp_jcode_home` hold this same non-reentrant mutex for their whole
/// body and may call `create_*_test_app` inside it, so a blocking lock here
/// self-deadlocks (this hung CI's TUI test step at the job timeout). When
/// `try_lock` fails because this thread holds the lock, the caller's own
/// exclusion already covers the transition; a cross-thread `try_lock` miss
/// falls back to the pre-serialization benign race for that one call.
/// The shared per-process test home that `create_test_app` installs when no
/// test has scoped its own `JCODE_HOME`.
fn shared_test_jcode_home() -> &'static std::path::Path {
    static TEST_HOME: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    TEST_HOME.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("jcode-test-home-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&path);
        path
    })
}

pub(super) fn ensure_test_jcode_home_if_unset() {
    if jcode_env::var_os("JCODE_HOME").is_some() {
        return;
    }

    // Serialize the unset -> set transition against tests that scope their
    // own JCODE_HOME under `lock_test_env`. The mutex is not reentrant and
    // several tests hold it while calling `create_test_app` (e.g. the
    // pinned-todo-band test), so a blocking `lock_test_env()` here would
    // self-deadlock whenever a preceding test removed JCODE_HOME on drop.
    // `try_lock` keeps the serialization when the lock is free and degrades
    // to the caller's own exclusion when this thread already holds it: if
    // try_lock fails because *we* hold the lock, no other thread can race
    // this read-modify-write anyway.
    let _env_lock = crate::storage::test_env_lock().try_lock();

    if jcode_env::var_os("JCODE_HOME").is_some() {
        return;
    }

    crate::env::set_var("JCODE_HOME", shared_test_jcode_home());
}

pub(super) fn clear_persisted_test_ui_state() {
    // Only wipe ambient files in the *shared* per-process test home, and only
    // while `JCODE_HOME` still points at it. `create_test_app` runs from ~800
    // sites without the env lock, so following whatever `JCODE_HOME` happens
    // to be set to deleted the ambient queue of a concurrently running test
    // that scoped its own temporary home (#1142). A scoped home starts from an
    // empty tempdir and has no stale ambient state to clear anyway.
    let home_is_shared = jcode_env::var_os("JCODE_HOME")
        .is_some_and(|home| std::path::Path::new(&home) == shared_test_jcode_home());
    if home_is_shared {
        let ambient_dir = shared_test_jcode_home().join("ambient");
        let _ = std::fs::remove_file(ambient_dir.join("queue.json"));
        let _ = std::fs::remove_file(ambient_dir.join("state.json"));
        let _ = std::fs::remove_file(ambient_dir.join("directives.json"));
        let _ = std::fs::remove_file(ambient_dir.join("visible_cycle.json"));
    }
    crate::tui::app::helpers::clear_ambient_info_cache_for_tests();
    crate::auth::AuthStatus::invalidate_cache();
}

pub(super) struct EnvRestoreGuard(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl EnvRestoreGuard {
    pub(super) fn capture(keys: impl IntoIterator<Item = &'static str>) -> Self {
        Self(
            keys.into_iter()
                .map(|key| (key, jcode_env::var_os(key)))
                .collect(),
        )
    }

    pub(super) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let guard = Self::capture([key]);
        crate::env::set_var(key, value);
        guard
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..) {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

/// Restores the whole process environment on drop. Login tests run the real
/// auth activation, which rewrites provider selectors, profile variables and
/// API keys no fixed key list anticipates; leaking them flips later tests.
pub(super) struct EnvSnapshotGuard(Vec<(std::ffi::OsString, std::ffi::OsString)>);

impl EnvSnapshotGuard {
    pub(super) fn capture() -> Self {
        Self(jcode_env::vars_os().collect())
    }
}

impl Drop for EnvSnapshotGuard {
    fn drop(&mut self) {
        let saved: std::collections::HashMap<_, _> = self.0.drain(..).collect();
        for (key, _) in jcode_env::vars_os() {
            if !saved.contains_key(&key) {
                crate::env::remove_var(&key);
            }
        }
        for (key, value) in saved {
            if jcode_env::var_os(&key).as_ref() != Some(&value) {
                crate::env::set_var(&key, &value);
            }
        }
    }
}

#[test]
fn auth_callback_environment_restores_unknown_values_on_return_and_unwind() {
    with_temp_jcode_home(|| {
        let _restore = EnvRestoreGuard::capture([
            "JCODE_TUI_SNAPSHOT_EXISTING",
            "JCODE_TUI_SNAPSHOT_REMOVED",
            "JCODE_TUI_SNAPSHOT_ADDED",
        ]);
        crate::env::set_var("JCODE_TUI_SNAPSHOT_EXISTING", "outer-界");
        crate::env::set_var("JCODE_TUI_SNAPSHOT_REMOVED", "outer");
        crate::env::remove_var("JCODE_TUI_SNAPSHOT_ADDED");
        for panic in [false, true] {
            let result = std::panic::catch_unwind(|| {
                let _scope = EnvSnapshotGuard::capture();
                crate::env::set_var("JCODE_TUI_SNAPSHOT_EXISTING", "changed");
                crate::env::remove_var("JCODE_TUI_SNAPSHOT_REMOVED");
                crate::env::set_var("JCODE_TUI_SNAPSHOT_ADDED", "new");
                assert!(!panic, "exercise callback unwind");
            });
            assert_eq!(result.is_err(), panic);
            assert_eq!(
                jcode_env::var("JCODE_TUI_SNAPSHOT_EXISTING").unwrap(),
                "outer-界"
            );
            assert_eq!(
                jcode_env::var("JCODE_TUI_SNAPSHOT_REMOVED").unwrap(),
                "outer"
            );
            assert!(jcode_env::var_os("JCODE_TUI_SNAPSHOT_ADDED").is_none());
        }
    });
}
