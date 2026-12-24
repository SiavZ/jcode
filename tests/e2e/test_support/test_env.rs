// Purpose: Give each end-to-end test a private jcode home and runtime directory and restore the environment afterwards.
// Invariants: One lock serialises all tests that change the environment. Telemetry and memory extraction stay off.
// Outbound module/file tree:
// tests/e2e/test_support/test_env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/lib.rs
// └── tests/e2e/test_support/mod.rs
use super::*;

static JCODE_HOME_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();

/// Directories handed out by `short_runtime_dir`. `TestEnvGuard` removes them,
/// so a failing test cleans up too.
static SHORT_RUNTIME_DIRS: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

/// Call it only while a `TestEnvGuard` is held.
pub(crate) fn short_runtime_dir(name: String) -> std::path::PathBuf {
    // Two test processes can read the same clock value.
    let name = format!("{name}-{}", std::process::id());
    #[cfg(unix)]
    let dir = std::path::PathBuf::from("/tmp").join(name);
    #[cfg(not(unix))]
    let dir = std::env::temp_dir().join(name);
    SHORT_RUNTIME_DIRS.lock().unwrap().push(dir.clone());
    dir
}

fn lock_jcode_home() -> std::sync::MutexGuard<'static, ()> {
    let mutex = JCODE_HOME_LOCK.get_or_init(|| Mutex::new(()));
    // Recover from poisoned state if a previous test panicked
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(crate) struct TestEnvGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev_home: Option<OsString>,
    prev_runtime_dir: Option<OsString>,
    prev_test_session: Option<OsString>,
    prev_debug_control: Option<OsString>,
    prev_runtime_provider: Option<OsString>,
    prev_active_provider: Option<OsString>,
    prev_openrouter_cache_namespace: Option<OsString>,
    _temp_home: tempfile::TempDir,
}

impl TestEnvGuard {
    pub(crate) fn new() -> Result<Self> {
        let lock = lock_jcode_home();
        let temp_home = tempfile::Builder::new()
            .prefix("jcode-e2e-home-")
            .tempdir()?;
        // No telemetry: a concurrency lease finishing at runtime shutdown otherwise recreates
        // telemetry_concurrency_v2/ after the TempDir is removed, leaking one dir per test.
        std::fs::write(temp_home.path().join("no_telemetry"), b"")?;
        let prev_home = jcode_env::var_os("JCODE_HOME");
        let prev_runtime_dir = jcode_env::var_os("JCODE_RUNTIME_DIR");
        let prev_test_session = jcode_env::var_os("JCODE_TEST_SESSION");
        let prev_debug_control = jcode_env::var_os("JCODE_DEBUG_CONTROL");
        let prev_runtime_provider = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");
        let prev_active_provider = jcode_env::var_os("JCODE_ACTIVE_PROVIDER");
        let prev_openrouter_cache_namespace = jcode_env::var_os("JCODE_OPENROUTER_CACHE_NAMESPACE");
        let runtime_dir = temp_home.path().join("runtime");
        std::fs::create_dir_all(&runtime_dir)?;

        // Canonical: macOS temp dirs sit under the /var symlink, which the
        // cloud-environment path check refuses, failing every shell tool.
        jcode::env::set_var("JCODE_HOME", temp_home.path().canonicalize()?);
        jcode::env::set_var("JCODE_RUNTIME_DIR", &runtime_dir);
        jcode::env::set_var("JCODE_TEST_SESSION", "1");
        jcode::env::set_var("JCODE_DEBUG_CONTROL", "1");
        jcode::env::remove_var("JCODE_RUNTIME_PROVIDER");
        jcode::env::remove_var("JCODE_ACTIVE_PROVIDER");
        jcode::env::remove_var("JCODE_OPENROUTER_CACHE_NAMESPACE");
        // Disable the memory sidecar/extraction in e2e runs. Its background
        // extraction makes its own provider `complete()` call, which would steal
        // a queued mock response from the scenario under test and make turn
        // outcomes nondeterministic across transports.
        jcode::env::set_var("JCODE_MEMORY_ENABLED", "0");
        jcode::env::set_var("JCODE_MEMORY_SIDECAR_ENABLED", "0");

        Ok(Self {
            _lock: lock,
            prev_home,
            prev_runtime_dir,
            prev_test_session,
            prev_debug_control,
            prev_runtime_provider,
            prev_active_provider,
            prev_openrouter_cache_namespace,
            _temp_home: temp_home,
        })
    }
}

impl Drop for TestEnvGuard {
    fn drop(&mut self) {
        for dir in SHORT_RUNTIME_DIRS.lock().unwrap().drain(..) {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(prev_home) = &self.prev_home {
            jcode::env::set_var("JCODE_HOME", prev_home);
        } else {
            jcode::env::remove_var("JCODE_HOME");
        }

        if let Some(prev_runtime_dir) = &self.prev_runtime_dir {
            jcode::env::set_var("JCODE_RUNTIME_DIR", prev_runtime_dir);
        } else {
            jcode::env::remove_var("JCODE_RUNTIME_DIR");
        }

        if let Some(prev_test_session) = &self.prev_test_session {
            jcode::env::set_var("JCODE_TEST_SESSION", prev_test_session);
        } else {
            jcode::env::remove_var("JCODE_TEST_SESSION");
        }

        if let Some(prev_debug_control) = &self.prev_debug_control {
            jcode::env::set_var("JCODE_DEBUG_CONTROL", prev_debug_control);
        } else {
            jcode::env::remove_var("JCODE_DEBUG_CONTROL");
        }

        if let Some(prev_runtime_provider) = &self.prev_runtime_provider {
            jcode::env::set_var("JCODE_RUNTIME_PROVIDER", prev_runtime_provider);
        } else {
            jcode::env::remove_var("JCODE_RUNTIME_PROVIDER");
        }

        if let Some(prev_active_provider) = &self.prev_active_provider {
            jcode::env::set_var("JCODE_ACTIVE_PROVIDER", prev_active_provider);
        } else {
            jcode::env::remove_var("JCODE_ACTIVE_PROVIDER");
        }

        if let Some(prev_openrouter_cache_namespace) = &self.prev_openrouter_cache_namespace {
            jcode::env::set_var(
                "JCODE_OPENROUTER_CACHE_NAMESPACE",
                prev_openrouter_cache_namespace,
            );
        } else {
            jcode::env::remove_var("JCODE_OPENROUTER_CACHE_NAMESPACE");
        }
    }
}

pub(crate) fn setup_test_env() -> Result<TestEnvGuard> {
    TestEnvGuard::new()
}

pub(crate) struct EnvVarGuard {
    name: &'static str,
    prev: Option<OsString>,
}

impl EnvVarGuard {
    pub(crate) fn set(name: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = jcode_env::var_os(name);
        jcode::env::set_var(name, value);
        Self { name, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.prev {
            jcode::env::set_var(self.name, prev);
        } else {
            jcode::env::remove_var(self.name);
        }
    }
}
