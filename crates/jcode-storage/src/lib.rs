// Purpose: Resolve runtime, durable, configuration and home paths and expose persistence and session APIs.
// Invariants: Honor thread-local pins until their own guard drops. Redirect unsandboxed tests and guard atomic writes against the real home.
// Outbound module/file tree:
// crates/jcode-storage/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/env_file_tests.rs
// ├── crates/jcode-storage/src/harness_name_tests.rs
// ├── crates/jcode-storage/src/permissions.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-storage/src/runtime_dir.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── external: anyhow [runtime]
// ├── external: dirs [runtime]
// └── external: rand [runtime]
// Inbound consuming file tree:
// crates/jcode-storage/src/lib.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/swarm_labels.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner_process.rs
// ├── crates/jcode-base/src/scratch_maintenance.rs
// ├── crates/jcode-base/src/session/maintenance.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-build-support/src/linux_prerelease.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-harness-api-server/src/timing.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/session_files.rs
// ├── crates/jcode-harness-api/src/edit_stats.rs
// ├── crates/jcode-harness-api/src/swarm_metadata.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-productivity-core/src/lib.rs
// ├── crates/jcode-productivity-core/src/scan.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-env/src/tests.rs
// ├── crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-schema-dialect/src/quirks.rs
// ├── crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints/tests.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_launcher.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/active_pids/tests.rs
// ├── crates/jcode-storage/src/env_file_tests.rs
// ├── crates/jcode-storage/src/harness_name_tests.rs
// ├── crates/jcode-storage/src/permissions.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// ├── crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
#![deny(unsafe_code)]
use anyhow::Result;
use std::path::{Path, PathBuf};

mod permissions;
mod persistence;
mod runtime_dir;
pub use permissions::*;
pub use persistence::*;
use runtime_dir::ensure_private_runtime_dir;
pub use runtime_dir::runtime_dir;

mod active_pids;
pub use active_pids::{
    SessionCounts, SessionPresence, StreamingGuard, active_pids_dir, active_session_ids,
    find_active_session_id_by_pid, internal_pids_dir, mark_streaming, prune_active_pids_owned_by,
    register_active_pid, session_counts, session_is_internal, session_presence,
    set_session_internal, streaming_pids_dir, streaming_session_ids, unmark_streaming,
    unregister_active_pid, user_session_counts, user_session_presence,
};

mod session_lease;
pub use session_lease::{
    SessionLease, SessionLeaseBlock, read_session_lease, remove_session_lease, session_lease_block,
    session_leases_dir, write_session_lease,
};

/// Serialize this crate's tests that mutate `JCODE_HOME`.
#[cfg(test)]
pub(crate) fn test_jcode_home_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

thread_local! {
    /// Pins on this thread, innermost last; each guard removes its own entry.
    /// The flag marks a pin that stands in for `JCODE_HOME` itself.
    static PINNED_JCODE_DIRS: std::cell::RefCell<Vec<(u64, PathBuf, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// While alive, [`jcode_dir`] returns the same directory on this thread, so one
/// store read-modify-write cannot read one home and write another if
/// `JCODE_HOME` changes mid-operation. The innermost live pin wins.
pub struct JcodeDirPin {
    id: u64,
    _not_send: std::marker::PhantomData<std::rc::Rc<()>>,
}

/// Resolve the jcode directory once and pin it for this thread.
pub fn pin_jcode_dir() -> Result<(PathBuf, JcodeDirPin)> {
    let dir = jcode_dir()?;
    let replaces_home =
        PINNED_JCODE_DIRS.with(|pins| pins.borrow().last().is_some_and(|pin| pin.2));
    Ok((dir.clone(), push_pin(dir, replaces_home)))
}

/// Use `dir` as this thread's `JCODE_HOME` (for [`jcode_dir`] and every path
/// derived from the home), overriding outer pins and the environment, until the
/// guard drops. Tests use it to give each fixture its own home while other
/// threads swap `JCODE_HOME`.
pub fn pin_jcode_dir_to(dir: PathBuf) -> JcodeDirPin {
    push_pin(dir, true)
}

fn push_pin(dir: PathBuf, replaces_home: bool) -> JcodeDirPin {
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    PINNED_JCODE_DIRS.with(|pins| pins.borrow_mut().push((id, dir, replaces_home)));
    JcodeDirPin {
        id,
        _not_send: std::marker::PhantomData,
    }
}

/// Whether a [`JcodeDirPin`] is live on this thread.
pub fn jcode_dir_is_pinned() -> bool {
    // The pin stack is gone only while the thread exits; nothing is pinned then.
    matches!(
        PINNED_JCODE_DIRS.try_with(|pins| !pins.borrow().is_empty()),
        Ok(true)
    )
}

impl Drop for JcodeDirPin {
    fn drop(&mut self) {
        // Fails only in thread teardown, when the slot and its pin are already gone.
        match PINNED_JCODE_DIRS.try_with(|pins| pins.borrow_mut().retain(|pin| pin.0 != self.id)) {
            Ok(()) | Err(std::thread::AccessError { .. }) => {}
        }
    }
}

pub fn jcode_dir() -> Result<PathBuf> {
    // During thread teardown the slot is gone, so resolve unpinned.
    if let Ok(Some(dir)) =
        PINNED_JCODE_DIRS.try_with(|pins| pins.borrow().last().map(|pin| pin.1.clone()))
    {
        return Ok(dir);
    }
    if let Some(path) = jcode_home_env() {
        return Ok(path);
    }

    let home = jcode_env::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
    Ok(home.join(".jcode"))
}

/// `$HOME/.jcode` regardless of `JCODE_HOME`, for state every jcode of this OS
/// user shares (notification broker, machine id). A test process gets
/// [`jcode_dir`] instead, which is never the real home.
pub fn user_jcode_dir() -> Result<PathBuf> {
    if is_test_process() {
        return jcode_dir();
    }
    let home = passwd_home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
    Ok(home.join(".jcode"))
}

/// `JCODE_HOME` as this process honors it. A test process never resolves the
/// OS user's live `~/.jcode`: when `JCODE_HOME` (or, unset, `$HOME/.jcode`)
/// lies inside it, the process gets one private temp home instead, so every
/// path derived from it (logs, locks, direct writes, [`user_home_path`],
/// [`app_config_dir`]) stays sandboxed. A test that points `HOME` at a temp dir
/// keeps its `$HOME/.jcode`. Normal binaries see the plain environment value.
fn jcode_home_env() -> Option<PathBuf> {
    if let Ok(Some(dir)) = PINNED_JCODE_DIRS.try_with(|pins| {
        pins.borrow()
            .last()
            .filter(|pin| pin.2)
            .map(|pin| pin.1.clone())
    }) {
        return Some(dir);
    }
    let configured = jcode_env::var_os("JCODE_HOME").map(PathBuf::from);
    if !is_test_process() {
        return configured;
    }
    // Container UIDs may have no passwd entry. Without a trusted home to
    // compare against, only an explicit test sandbox may override our temp dir.
    if configured.is_none() && passwd_home_dir().is_none() {
        return Some(test_process_jcode_home().clone());
    }
    let effective = configured
        .clone()
        .or_else(|| jcode_env::home_dir().map(|home| home.join(".jcode")));
    match effective {
        Some(path) if !inside_real_jcode_home(&path) => configured,
        _ => Some(test_process_jcode_home().clone()),
    }
}

/// The temp home of a test process that has no sandboxed `JCODE_HOME`.
/// Created once, owner-only, and announced once on stderr.
fn test_process_jcode_home() -> &'static PathBuf {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        // shortcut: the directory outlives the process; the OS temp cleaner removes it.
        let dir = std::env::temp_dir().join(format!(
            "jcode-test-home-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        ensure_private_runtime_dir(&dir);
        // Resolve symlinked temp roots (macOS /var -> /private/var): stores refuse symlinked paths.
        let dir = dir.canonicalize().unwrap_or(dir);
        eprintln!(
            "jcode: test process has no sandboxed JCODE_HOME; using {} instead of ~/.jcode",
            dir.display()
        );
        dir
    })
}

/// Whether `JCODE_HOME` redirects this process away from the user's real
/// `~/.jcode` directory.
///
/// Sandboxed runs must not consult machine-global resources, such as the macOS
/// Keychain, that cannot be redirected beneath `JCODE_HOME`. A test process
/// always counts as sandboxed.
pub fn running_with_sandboxed_home() -> bool {
    if is_test_process() {
        return true;
    }
    let Some(configured) = jcode_env::var_os("JCODE_HOME").map(PathBuf::from) else {
        return false;
    };
    let Some(default) = passwd_home_dir().map(|home| home.join(".jcode")) else {
        return true;
    };

    match (configured.canonicalize(), default.canonicalize()) {
        (Ok(configured), Ok(default)) => configured != default,
        _ => configured != default,
    }
}

pub fn logs_dir() -> Result<PathBuf> {
    Ok(jcode_dir()?.join("logs"))
}

/// Durable state directory for state that must survive reboots.
///
/// [`runtime_dir`] typically resolves to a tmpfs (for example
/// `/run/user/<uid>` on Linux) that is wiped on reboot, so it must only hold
/// sockets and truly ephemeral state. State that has to outlive a reboot,
/// such as swarm plans and member records, belongs here instead: it resolves
/// to `~/.jcode/state` (respecting `JCODE_HOME`).
///
/// When `JCODE_RUNTIME_DIR` is set (tests and sandboxed temp servers), it
/// takes precedence so isolated runs never touch the real jcode home.
pub fn durable_state_dir() -> PathBuf {
    if let Ok(dir) = jcode_env::var("JCODE_RUNTIME_DIR") {
        return PathBuf::from(dir).join("durable-state");
    }
    match jcode_dir() {
        Ok(dir) => dir.join("state"),
        Err(_) => runtime_dir().join("durable-state"),
    }
}

/// Resolve jcode's app-owned config directory.
///
/// Default location is the platform config dir + `jcode` (for example
/// `~/.config/jcode` on Linux). When `JCODE_HOME` is set, sandbox this under
/// `$JCODE_HOME/config/jcode` so self-dev/tests do not leak into the user's
/// real config directory.
pub fn app_config_dir() -> Result<PathBuf> {
    if let Some(path) = jcode_home_env() {
        return Ok(path.join("config").join("jcode"));
    }

    let config_dir =
        jcode_env::config_dir().ok_or_else(|| anyhow::anyhow!("No config directory found"))?;
    Ok(config_dir.join("jcode"))
}

/// Resolve a path under the user's home directory, but sandbox it under
/// `$JCODE_HOME/external/` when `JCODE_HOME` is set.
///
/// This keeps external provider auth files isolated during tests and sandboxed
/// runs without changing default on-disk locations for normal users.
pub fn user_home_path(relative: impl AsRef<Path>) -> Result<PathBuf> {
    let relative = relative.as_ref();
    if relative.is_absolute() {
        anyhow::bail!(
            "user_home_path expects a relative path, got {}",
            relative.display()
        );
    }

    if let Some(path) = jcode_home_env() {
        return Ok(path.join("external").join(relative));
    }

    let home = jcode_env::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
    Ok(home.join(relative))
}

static TEST_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mark this process as a test harness (test env locks and sandboxes call this).
pub fn mark_test_process() {
    TEST_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Recognize both Cargo test artifact layouts without matching installed binaries.
pub fn is_test_process() -> bool {
    static HARNESS_EXE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    TEST_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
        || *HARNESS_EXE
            .get_or_init(|| std::env::current_exe().is_ok_and(|exe| is_harness_exe(&exe)))
}

/// Cargo 1.100 can run tests from `build/<package>/<hash>/out/` instead of
/// `deps/`. The directory hash must match the test executable's suffix.
fn is_harness_exe(exe: &Path) -> bool {
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else {
        return false;
    };
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    let Some((krate, hash)) = stem.rsplit_once('-') else {
        return false;
    };
    !krate.is_empty()
        && hash.len() == 16
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && (dir.ends_with("deps")
            || (dir.ends_with(Path::new(hash).join("out"))
                && dir.ancestors().nth(3).is_some_and(|p| p.ends_with("build"))))
}

/// A test that loses its `JCODE_HOME` sandbox falls back to `~/.jcode` and would
/// overwrite the user's live credentials. Fail that test instead of writing.
fn assert_test_process_spares_real_jcode_home(path: &Path) {
    assert!(
        !is_test_process() || !inside_real_jcode_home(path),
        "test process refused to write {} inside the real jcode home; \
         give the test a temp JCODE_HOME (lock_test_env + sandbox helper)",
        path.display(),
    );
}

/// Whether `path` is the OS user's `~/.jcode` or inside it, following symlinks
/// of any existing ancestor. The user's home comes from the passwd entry, so a
/// test that points `HOME` at a temp dir may use that dir's `.jcode`.
fn inside_real_jcode_home(path: &Path) -> bool {
    passwd_home_dir().is_some_and(|home| path_inside(path, &home.join(".jcode")))
}

fn path_inside(path: &Path, real: &Path) -> bool {
    let canonical = |path: &Path| {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        path.ancestors()
            // A missing ancestor cannot be canonicalized; the next one up is tried.
            .find_map(
                |ancestor| match (ancestor.canonicalize(), path.strip_prefix(ancestor)) {
                    (Ok(real), Ok(rest)) => Some(real.join(rest)),
                    _ => None,
                },
            )
            .unwrap_or_else(|| path.clone())
    };
    path.starts_with(real) || canonical(path).starts_with(canonical(real))
}

/// The OS user's home from the passwd database, ignoring `$HOME`, so a test
/// that points `HOME` elsewhere cannot hide the real one.
#[cfg(unix)]
fn passwd_home_dir() -> Option<PathBuf> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| jcode_sys::passwd_home_dir(jcode_sys::getuid()))
        .clone()
}

#[cfg(not(unix))]
fn passwd_home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

#[cfg(test)]
mod harness_name_tests;

#[cfg(test)]
mod env_file_tests;
