// Purpose: Hold the environment lock and load the provider init tests.
// Invariants: EnvLock clears inherited provider selection and restores it when dropped.
// Outbound module/file tree:
// src/cli/provider_init_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── src/cli/provider_init.rs
// ├── src/cli/provider_init/tests/choice_mapping.rs
// ├── src/cli/provider_init/tests/explicit_credentials.rs
// ├── src/cli/provider_init/tests/external_auth_consent.rs
// ├── src/cli/provider_init/tests/login_menu.rs
// ├── src/cli/provider_init/tests/profile_env.rs
// ├── src/cli/provider_init/tests/runtime_init.rs
// ├── src/cli/provider_init_helpers_01_tests.rs
// └── src/cli/provider_init_serverless_tests.rs
use super::*;
use std::sync::{Mutex, OnceLock};

#[path = "provider_init/tests/choice_mapping.rs"]
mod choice_mapping;
#[path = "provider_init/tests/explicit_credentials.rs"]
mod explicit_credentials;
#[path = "provider_init/tests/external_auth_consent.rs"]
mod external_auth_consent;
#[path = "provider_init/tests/login_menu.rs"]
mod login_menu;
#[path = "provider_init/tests/profile_env.rs"]
mod profile_env;
#[path = "provider_init/tests/runtime_init.rs"]
mod runtime_init;

static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Both env locks, held with the calling session's provider selection cleared
/// as in CI. A jcode session exports JCODE_PROVIDER_PROFILE_NAME and friends,
/// which would otherwise steer provider init in these tests. Holding the
/// crate-wide lock too means no other test is mid-way through changing env.
struct EnvLock {
    inherited: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    _env: std::sync::MutexGuard<'static, ()>,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Drop for EnvLock {
    fn drop(&mut self) {
        for (key, _) in jcode_env::vars_os()
            .filter(|(key, _)| key.to_str().is_some_and(is_session_provider_selection))
        {
            crate::env::remove_var(key);
        }
        for (key, value) in &self.inherited {
            crate::env::set_var(key, value);
        }
    }
}

fn is_session_provider_selection(key: &str) -> bool {
    matches!(
        key,
        "JCODE_ACTIVE_PROVIDER"
            | "JCODE_RUNTIME_PROVIDER"
            | "JCODE_NAMED_PROVIDER_PROFILE"
            | "JCODE_PROVIDER_PROFILE_ACTIVE"
            | "JCODE_PROVIDER_PROFILE_NAME"
    ) || key.starts_with("JCODE_OPENROUTER_")
        || key.starts_with("JCODE_ANTHROPIC_")
}

fn lock_env() -> EnvLock {
    let mutex = ENV_LOCK.get_or_init(|| Mutex::new(()));
    let guard = match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let env = crate::storage::lock_test_env();
    let inherited: Vec<_> = jcode_env::vars_os()
        .filter(|(key, _)| key.to_str().is_some_and(is_session_provider_selection))
        .collect();
    for (key, _) in &inherited {
        crate::env::remove_var(key);
    }
    EnvLock {
        inherited,
        _env: env,
        _guard: guard,
    }
}

#[path = "provider_init_serverless_tests.rs"]
mod provider_init_serverless_tests;

include!("provider_init_helpers_01_tests.rs");
