// Purpose: Clear and restore the login environment variables and point the runtime at the fake server.
// Invariants: One lock serialises all tests in this program.
// Outbound module/file tree:
// tests/auth_login_flow/test_env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── src/lib.rs
use anyhow::Result;
use jcode::auth::AuthStatus;
use jcode::provider_catalog::openai_compatible_profiles;
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, OnceLock};

static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn lock_env() -> MutexGuard<'static, ()> {
    ENV_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn tracked_env_vars() -> Vec<String> {
    let mut keys: HashSet<String> = [
        "HOME",
        "APPDATA",
        "XDG_CONFIG_HOME",
        "JCODE_HOME",
        "NO_PROXY",
        "no_proxy",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_AUTH_HEADER_NAME",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_PROVIDER",
        "JCODE_OPENROUTER_NO_FALLBACK",
        "OPENROUTER_API_KEY",
        "AUTH_FLOW_TEST_KEY",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();

    for profile in openai_compatible_profiles() {
        keys.insert(profile.api_key_env.to_string());
    }

    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort();
    keys
}

pub(super) struct TestEnv {
    _lock: MutexGuard<'static, ()>,
    saved: Vec<(String, Option<String>)>,
    temp: tempfile::TempDir,
}

impl TestEnv {
    pub(super) fn new() -> Result<Self> {
        let lock = lock_env();
        let temp = tempfile::Builder::new()
            .prefix("jcode-auth-flow-")
            .tempdir()?;
        let saved = tracked_env_vars()
            .into_iter()
            .map(|key| {
                let value = jcode_env::var(&key).ok();
                (key, value)
            })
            .collect::<Vec<_>>();

        for (key, _) in &saved {
            jcode::env::remove_var(key);
        }

        jcode::env::set_var("HOME", temp.path());
        jcode::env::set_var("XDG_CONFIG_HOME", temp.path().join("config"));
        jcode::env::set_var("APPDATA", temp.path().join("AppData").join("Roaming"));
        jcode::env::set_var("JCODE_HOME", temp.path().join("jcode-home"));
        jcode::env::set_var("NO_PROXY", "127.0.0.1,localhost");
        jcode::env::set_var("no_proxy", "127.0.0.1,localhost");
        AuthStatus::invalidate_cache();

        Ok(Self {
            _lock: lock,
            saved,
            temp,
        })
    }

    pub(super) fn configure_openai_compatible_runtime(
        &self,
        api_base: &str,
        cache_namespace: &str,
        key: Option<&str>,
        allow_no_auth: bool,
    ) {
        let _ = self.temp.path();
        jcode::env::set_var("JCODE_OPENROUTER_API_BASE", api_base);
        jcode::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", "AUTH_FLOW_TEST_KEY");
        jcode::env::set_var("JCODE_OPENROUTER_ENV_FILE", "auth-flow-test.env");
        jcode::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", cache_namespace);
        jcode::env::set_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
        jcode::env::set_var("JCODE_OPENROUTER_MODEL_CATALOG", "1");
        if let Some(key) = key {
            jcode::env::set_var("AUTH_FLOW_TEST_KEY", key);
        } else {
            jcode::env::remove_var("AUTH_FLOW_TEST_KEY");
        }
        if allow_no_auth {
            jcode::env::set_var("JCODE_OPENROUTER_ALLOW_NO_AUTH", "1");
        } else {
            jcode::env::remove_var("JCODE_OPENROUTER_ALLOW_NO_AUTH");
        }
        AuthStatus::invalidate_cache();
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        AuthStatus::invalidate_cache();
        for (key, value) in &self.saved {
            if let Some(value) = value {
                jcode::env::set_var(key, value);
            } else {
                jcode::env::remove_var(key);
            }
        }
        AuthStatus::invalidate_cache();
    }
}
