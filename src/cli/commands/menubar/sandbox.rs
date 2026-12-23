// Purpose: Resolve the per-user menu bar state directory and detect sandboxed processes.
// Invariants: The home directory comes from the passwd database, never from HOME.
// Outbound module/file tree:
// src/cli/commands/menubar/sandbox.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// └── external: std [runtime]
/// Resolve the directory holding the *global* (per-OS-user) menu bar singleton
/// state - the "only one helper" lock and the helper pid file.
///
/// The macOS menu bar is a single per-login-session resource shared by every
/// jcode process for this user, so this state must live at a fixed location
/// that does **not** depend on `$JCODE_HOME`. Sandboxes (tests, self-dev,
/// onboarding) override `$JCODE_HOME` with throwaway temp dirs; anchoring to
/// the real home (`$HOME/.jcode`) gives every process the same lock inode so
/// the singleton actually holds across them. For a normal (non-sandboxed)
/// launch this is exactly `crate::storage::jcode_dir()`, so behavior for the
/// real user is unchanged.
#[cfg(target_os = "macos")]
pub(super) fn global_menubar_dir() -> Option<std::path::PathBuf> {
    let home = real_user_home()?;
    let dir = home.join(".jcode");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

/// True when this process is a sandboxed jcode that must not own the real
/// user's global menu bar. A throwaway `$JCODE_HOME` (anything other than the
/// real `~/.jcode`) or an explicit test/temp marker means "sandbox".
#[cfg(target_os = "macos")]
pub(super) fn running_in_menubar_sandbox() -> bool {
    is_menubar_sandbox(
        env_truthy("JCODE_TEST_SESSION") || crate::storage::is_test_process(),
        env_truthy("JCODE_TEMP_SERVER"),
        jcode_env::var_os("JCODE_HOME").as_deref(),
        jcode_env::var_os("HOME").as_deref(),
        real_user_home().as_deref(),
    )
}

/// Home directory of the current OS user from the passwd database. Unlike
/// `jcode_env::home_dir()` this ignores `$HOME`, so test harnesses that override
/// `HOME` cannot relocate the global menu bar lock. There is deliberately no
/// `$HOME` fallback: if passwd fails we cannot tell a real HOME from an
/// override, so the helper is skipped entirely (fail closed).
#[cfg(target_os = "macos")]
fn real_user_home() -> Option<std::path::PathBuf> {
    passwd_home_dir()
}

#[cfg(any(target_os = "macos", all(unix, test)))]
pub(super) fn passwd_home_dir() -> Option<std::path::PathBuf> {
    passwd_home_dir_for_uid(jcode_sys::getuid())
}

#[cfg(any(target_os = "macos", all(unix, test)))]
pub(super) fn passwd_home_dir_for_uid(uid: libc::uid_t) -> Option<std::path::PathBuf> {
    jcode_sys::passwd_home_dir(uid)
}

#[cfg(target_os = "macos")]
fn env_truthy(key: &str) -> bool {
    jcode_env::var(key)
        .ok()
        .map(|value| {
            let trimmed = value.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

/// Pure decision for [`running_in_menubar_sandbox`], split out so it can be
/// unit-tested without mutating process-global environment state.
///
/// - An explicit test/temp marker forces "sandbox".
/// - A `$JCODE_HOME` that differs from the real `~/.jcode` is a sandbox home.
/// - A `$HOME` that differs from the passwd home is a sandbox (a process with a
///   foreign HOME must not own the user's menu bar).
/// - No override (or an override equal to the real home) is the real user.
#[cfg(any(target_os = "macos", all(test, unix)))]
pub(super) fn is_menubar_sandbox(
    test_session: bool,
    temp_server: bool,
    custom_home: Option<&std::ffi::OsStr>,
    env_home: Option<&std::ffi::OsStr>,
    real_home: Option<&std::path::Path>,
) -> bool {
    if test_session || temp_server {
        return true;
    }
    // passwd lookup failed: no trustworthy home, so no safe global lock
    // location. Fail closed rather than trusting a possibly overridden $HOME.
    let Some(real_home) = real_home else {
        return true;
    };
    let real_home = Some(real_home);
    let normalize =
        |path: &std::path::Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    if let (Some(env_home), Some(real)) = (env_home, real_home)
        && !env_home.is_empty()
        && normalize(std::path::Path::new(env_home)) != normalize(real)
    {
        return true;
    }
    let real_jcode_home = real_home.map(|home| home.join(".jcode"));
    let real_jcode_home = real_jcode_home.as_deref();

    // No explicit override: the real user's default `~/.jcode`.
    let Some(custom_home) = custom_home else {
        return false;
    };
    let custom = std::path::Path::new(custom_home);
    let Some(real) = real_jcode_home else {
        // No real home to compare against: treat any explicit override as a sandbox.
        return true;
    };
    normalize(custom) != normalize(real)
}
