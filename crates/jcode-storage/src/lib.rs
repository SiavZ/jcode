use anyhow::Result;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(windows)]
use std::collections::{HashMap, HashSet};
#[cfg(windows)]
use std::sync::{LazyLock, Mutex};
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
const SECRET_HARDEN_CACHE_TTL: Duration = Duration::from_secs(60);
#[cfg(windows)]
const SECRET_HARDEN_FAILURE_BACKOFF: Duration = Duration::from_secs(5);
#[cfg(windows)]
const SECRET_HARDEN_DEFER_DELAY: Duration = Duration::from_secs(30);

#[cfg(windows)]
#[derive(Clone, Copy)]
enum SecretHardenAttempt {
    InFlight,
    Succeeded(Instant),
    Failed(Instant),
}

#[cfg(windows)]
#[derive(Default)]
struct SecretHardenState {
    directories: HashMap<PathBuf, SecretHardenAttempt>,
    files: HashMap<PathBuf, SecretHardenAttempt>,
    pending_directories: HashSet<PathBuf>,
    pending_files: HashSet<PathBuf>,
    worker_running: bool,
}

#[cfg(windows)]
impl SecretHardenState {
    /// Queue a path for best-effort hardening. Returns true when the caller
    /// should start the single worker for this process.
    fn enqueue(&mut self, path: &Path, directory: bool, now: Instant) -> bool {
        let attempted = if directory {
            &self.directories
        } else {
            &self.files
        };
        let should_suppress = match attempted.get(path) {
            Some(SecretHardenAttempt::InFlight) => true,
            Some(SecretHardenAttempt::Succeeded(attempted_at)) => {
                now.saturating_duration_since(*attempted_at) < SECRET_HARDEN_CACHE_TTL
            }
            Some(SecretHardenAttempt::Failed(attempted_at)) => {
                now.saturating_duration_since(*attempted_at) < SECRET_HARDEN_FAILURE_BACKOFF
            }
            None => false,
        };
        if should_suppress {
            return false;
        }

        if directory {
            self.pending_directories.insert(path.to_path_buf());
        } else {
            self.pending_files.insert(path.to_path_buf());
        }
        if self.worker_running {
            false
        } else {
            self.worker_running = true;
            true
        }
    }
}

#[cfg(windows)]
static SECRET_HARDEN_STATE: LazyLock<Mutex<SecretHardenState>> =
    LazyLock::new(|| Mutex::new(SecretHardenState::default()));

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

/// Platform-aware runtime directory for sockets and ephemeral state.
///
/// - Linux: `$XDG_RUNTIME_DIR` (typically `/run/user/<uid>`)
/// - macOS: `$TMPDIR` (per-user, e.g. `/var/folders/xx/.../T/`)
/// - Fallback: `std::env::temp_dir()`
///
/// Can be overridden with `$JCODE_RUNTIME_DIR`.
pub fn runtime_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("JCODE_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(dir) = std::env::var("TMPDIR") {
            return PathBuf::from(dir);
        }
    }

    let dir = fallback_runtime_dir();
    ensure_private_runtime_dir(&dir);
    dir
}

fn fallback_runtime_dir() -> PathBuf {
    std::env::temp_dir().join(format!("jcode-{}", runtime_user_discriminator()))
}

#[cfg(unix)]
fn runtime_user_discriminator() -> String {
    unsafe { libc::geteuid() }.to_string()
}

#[cfg(not(unix))]
fn runtime_user_discriminator() -> String {
    let raw = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".to_string());
    let sanitized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "user".to_string()
    } else {
        sanitized
    }
}

fn ensure_private_runtime_dir(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(unix)]
    {
        let _ = jcode_core::fs::set_directory_permissions_owner_only(path);
    }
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

    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
    Ok(home.join(".jcode"))
}

/// `$HOME/.jcode` regardless of `JCODE_HOME`, for state every jcode of this OS
/// user shares (notification broker, machine id). A test process gets
/// [`jcode_dir`] instead, which is never the real home.
pub fn user_jcode_dir() -> Result<PathBuf> {
    if is_test_process() {
        return jcode_dir();
    }
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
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
    let configured = std::env::var_os("JCODE_HOME").map(PathBuf::from);
    if !is_test_process() {
        return configured;
    }
    let effective = configured
        .clone()
        .or_else(|| dirs::home_dir().map(|home| home.join(".jcode")));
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
    let Some(configured) = std::env::var_os("JCODE_HOME").map(PathBuf::from) else {
        return false;
    };
    let Some(default) = dirs::home_dir().map(|home| home.join(".jcode")) else {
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
    if let Ok(dir) = std::env::var("JCODE_RUNTIME_DIR") {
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
        dirs::config_dir().ok_or_else(|| anyhow::anyhow!("No config directory found"))?;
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

    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory"))?;
    Ok(home.join(relative))
}

/// Best-effort startup hardening for local config dirs that may store credentials.
///
/// This intentionally ignores failures so startup does not fail on exotic
/// filesystems, but it narrows exposure on typical Unix systems.
pub fn harden_user_config_permissions() {
    #[cfg(windows)]
    {
        if let Some(config_dir) = dirs::config_dir() {
            let jcode_config_dir = config_dir.join("jcode");
            if jcode_config_dir.exists() {
                schedule_windows_path_hardening(&jcode_config_dir, true);
            }
        }

        if let Ok(jcode_home) = jcode_dir()
            && jcode_home.exists()
        {
            schedule_windows_path_hardening(&jcode_home, true);
        }
        return;
    }

    #[cfg(not(windows))]
    {
        if let Some(config_dir) = dirs::config_dir() {
            let jcode_config_dir = config_dir.join("jcode");
            if jcode_config_dir.exists() {
                let _ = jcode_core::fs::set_directory_permissions_owner_only(&jcode_config_dir);
            }
        }

        if let Ok(jcode_home) = jcode_dir()
            && jcode_home.exists()
        {
            let _ = jcode_core::fs::set_directory_permissions_owner_only(&jcode_home);
        }
    }
}

/// Best-effort hardening for a secret-bearing file and its parent directory.
///
/// This is used before reading credential files so legacy permissive modes can
/// be tightened opportunistically.
pub fn harden_secret_file_permissions(path: &Path) {
    #[cfg(windows)]
    {
        harden_secret_file_permissions_windows(path);
        return;
    }

    #[cfg(not(windows))]
    {
        if let Some(parent) = path.parent() {
            let _ = jcode_core::fs::set_directory_permissions_owner_only(parent);
        }
        if path.exists() {
            let _ = jcode_core::fs::set_permissions_owner_only(path);
        }
    }
}

#[cfg(windows)]
fn harden_secret_file_permissions_windows(path: &Path) {
    // Windows ACL replacement is substantially more expensive than chmod and
    // security products can amplify it into seconds. Credential readers call
    // this helper frequently, including on the startup and TUI render paths.
    // Read-time hardening is opportunistic, while Jcode's own secret writes
    // harden synchronously below. Defer the opportunistic repair so first-frame
    // latency does not inherit multi-second SetNamedSecurityInfoW calls. The
    // worker coalesces repeated probes and retries paths after a short TTL.
    if let Some(parent) = path.parent() {
        schedule_windows_path_hardening(parent, true);
    }
    if path.exists() {
        schedule_windows_path_hardening(path, false);
    }
}

#[cfg(windows)]
fn schedule_windows_path_hardening(path: &Path, directory: bool) {
    let should_spawn = {
        let Ok(mut state) = SECRET_HARDEN_STATE.lock() else {
            return;
        };
        state.enqueue(path, directory, Instant::now())
    };

    if !should_spawn {
        return;
    }

    if std::thread::Builder::new()
        .name("jcode-windows-acl-harden".to_string())
        .spawn(|| {
            std::thread::sleep(SECRET_HARDEN_DEFER_DELAY);
            run_windows_hardening_worker();
        })
        .is_err()
        && let Ok(mut state) = SECRET_HARDEN_STATE.lock()
    {
        state.worker_running = false;
    }
}

#[cfg(windows)]
fn run_windows_hardening_worker() {
    loop {
        let (directories, files) = {
            let Ok(mut state) = SECRET_HARDEN_STATE.lock() else {
                return;
            };
            if state.pending_directories.is_empty() && state.pending_files.is_empty() {
                state.worker_running = false;
                return;
            }
            let directories = std::mem::take(&mut state.pending_directories);
            let files = std::mem::take(&mut state.pending_files);
            // Mark attempts before releasing the lock. Otherwise render-time
            // probes can requeue the same paths while a slow ACL call is in
            // flight, keeping the worker in an endless hardening loop.
            for path in &directories {
                state
                    .directories
                    .insert(path.clone(), SecretHardenAttempt::InFlight);
            }
            for path in &files {
                state
                    .files
                    .insert(path.clone(), SecretHardenAttempt::InFlight);
            }
            (directories, files)
        };

        let mut directory_results = Vec::with_capacity(directories.len());
        for path in &directories {
            let succeeded = jcode_core::fs::set_directory_permissions_owner_only(path).is_ok();
            directory_results.push((path.clone(), succeeded));
        }
        let mut file_results = Vec::with_capacity(files.len());
        for path in &files {
            let succeeded =
                !path.exists() || jcode_core::fs::set_permissions_owner_only(path).is_ok();
            file_results.push((path.clone(), succeeded));
        }

        let Ok(mut state) = SECRET_HARDEN_STATE.lock() else {
            return;
        };
        let completed_at = Instant::now();
        for (path, succeeded) in directory_results {
            state.directories.insert(
                path,
                if succeeded {
                    SecretHardenAttempt::Succeeded(completed_at)
                } else {
                    SecretHardenAttempt::Failed(completed_at)
                },
            );
        }
        for (path, succeeded) in file_results {
            state.files.insert(
                path,
                if succeeded {
                    SecretHardenAttempt::Succeeded(completed_at)
                } else {
                    SecretHardenAttempt::Failed(completed_at)
                },
            );
        }
        if state.pending_directories.is_empty() && state.pending_files.is_empty() {
            state.worker_running = false;
            return;
        }
        // New paths arrived while the ACL calls were running. Process them in
        // this worker without another startup delay.
        drop(state);
    }
}

/// Validate an external auth file managed by another tool before reading it.
///
/// jcode intentionally avoids mutating these files. We also reject obvious risky
/// cases like symlinks so a remembered trust decision stays bound to a real file
/// path rather than an arbitrary redirect.
pub fn validate_external_auth_file(path: &Path) -> Result<PathBuf> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| {
        anyhow::anyhow!(
            "Failed to inspect external auth file {}: {}",
            path.display(),
            e
        )
    })?;
    if metadata.file_type().is_symlink() {
        anyhow::bail!(
            "Refusing to read external auth file via symlink: {}",
            path.display()
        );
    }
    if !metadata.is_file() {
        anyhow::bail!(
            "External auth path is not a regular file: {}",
            path.display()
        );
    }
    std::fs::canonicalize(path).map_err(|e| {
        anyhow::anyhow!(
            "Failed to canonicalize external auth file {}: {}",
            path.display(),
            e
        )
    })
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    if !path.exists() {
        std::fs::create_dir_all(path)?;
        jcode_core::fs::set_directory_permissions_owner_only(path)?;
    }
    Ok(())
}

pub fn write_text_secret(path: &Path, content: &str) -> Result<()> {
    write_bytes_inner(path, content.as_bytes(), true, true)
}

pub fn upsert_env_file_value(path: &Path, env_key: &str, value: Option<&str>) -> Result<()> {
    let mut key_bytes = env_key.bytes();
    let key_is_safe = key_bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && key_bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if !key_is_safe {
        anyhow::bail!("invalid environment variable name");
    }
    if value.is_some_and(|value| value.contains(['\r', '\n'])) {
        anyhow::bail!("environment variable value cannot contain a newline");
    }

    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let prefix = format!("{}=", env_key);

    let mut lines = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        if line.starts_with(&prefix) {
            replaced = true;
            if let Some(value) = value {
                lines.push(format!("{}={}", env_key, value));
            }
        } else {
            lines.push(line.to_string());
        }
    }

    if !replaced && let Some(value) = value {
        lines.push(format!("{}={}", env_key, value));
    }

    let mut content = lines.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }
    write_text_secret(path, &content)
}

pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, true, false)
}

pub fn write_json_secret<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, true, true)
}

/// Fast JSON write: atomic rename but no fsync. Good for frequent saves where
/// durability on power loss is not critical (e.g., session saves during tool execution).
/// Data is still safe against process crashes (atomic rename protects against partial writes).
pub fn write_json_fast<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_json_inner(path, value, false, false)
}

/// Atomically write raw bytes to `path` (temp file + rename), fsync'd for
/// durability. Used for editing user config files where a torn write would be
/// catastrophic.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    write_bytes_inner(path, bytes, true, false)
}

fn write_json_inner<T: Serialize + ?Sized>(
    path: &Path,
    value: &T,
    durable: bool,
    secret: bool,
) -> Result<()> {
    // Serialize directly into the atomic temporary file. Materializing the
    // entire JSON document first duplicates large transcripts and picker indexes
    // on every save and leaves those transient allocations in allocator arenas.
    write_atomic_inner(path, durable, secret, |writer| {
        serde_json::to_writer(writer, value)?;
        Ok(())
    })
}

static TEST_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mark this process as a test harness (test env locks and sandboxes call this).
pub fn mark_test_process() {
    TEST_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Cargo test harnesses, unit and integration alike, run from `target/**/deps/`;
/// installed and `target/<profile>/` binaries never do.
pub fn is_test_process() -> bool {
    static HARNESS_EXE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    TEST_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
        || *HARNESS_EXE
            .get_or_init(|| std::env::current_exe().is_ok_and(|exe| is_harness_exe(&exe)))
}

/// A cargo test harness: `deps/<crate>-<16 lowercase hex>[.exe]`. A real binary
/// someone put in a folder named `deps` lacks the hash and keeps its real home.
fn is_harness_exe(exe: &Path) -> bool {
    let in_deps = exe.parent().and_then(Path::file_name) == Some("deps".as_ref());
    let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    in_deps
        && stem.rsplit_once('-').is_some_and(|(krate, hash)| {
            !krate.is_empty()
                && hash.len() == 16
                && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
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
    passwd_home_dir()
        .or_else(dirs::home_dir)
        .is_some_and(|home| path_inside(path, &home.join(".jcode")))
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
    HOME.get_or_init(|| {
        use std::os::unix::ffi::OsStrExt;
        let mut buf = vec![0 as libc::c_char; 16 * 1024];
        // SAFETY: zeroed `passwd` is a valid out-parameter for getpwuid_r.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers reference live, correctly sized buffers owned here.
        let rc = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut pwd,
                buf.as_mut_ptr(),
                buf.len(),
                &mut result,
            )
        };
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: pw_dir is a NUL-terminated string inside `buf`, which is alive.
        let dir = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) }.to_bytes();
        (!dir.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(dir)))
    })
    .clone()
}

#[cfg(not(unix))]
fn passwd_home_dir() -> Option<PathBuf> {
    None
}

fn write_bytes_inner(path: &Path, bytes: &[u8], durable: bool, secret: bool) -> Result<()> {
    write_atomic_inner(path, durable, secret, |writer| {
        writer.write_all(bytes)?;
        Ok(())
    })
}

fn write_atomic_inner(
    path: &Path,
    durable: bool,
    secret: bool,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> Result<()>,
) -> Result<()> {
    assert_test_process_spares_real_jcode_home(path);
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
        if secret {
            // Writes remain strict even though read-time legacy repair is
            // deferred on Windows. Harden the container before any secret
            // bytes are created so a permissive inherited ACL is never
            // published, even briefly.
            jcode_core::fs::set_directory_permissions_owner_only(parent)?;
        }
    }

    let pid = std::process::id();
    let nonce: u64 = rand::random();
    let tmp_path = path.with_extension(format!("tmp.{}.{}", pid, nonce));

    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp_path)?;
        if secret {
            jcode_core::fs::set_permissions_owner_only(&tmp_path)?;
        }
        let mut writer = std::io::BufWriter::new(file);
        write(&mut writer)?;
        let file = writer
            .into_inner()
            .map_err(|e| anyhow::anyhow!("flush failed: {}", e))?;

        if durable {
            file.sync_all()?;
        }

        if path.exists() {
            let bak_path = path.with_extension("bak");
            if secret {
                jcode_core::fs::set_permissions_owner_only(path)?;
            }
            // Preserve the previous version as .bak without ever leaving the
            // primary path missing. On Unix, rename(tmp, path) atomically
            // replaces the destination, so the backup can be a hard link to
            // the old inode: concurrent readers always see either the old or
            // the new content, never ENOENT. (The old rename-away approach
            // opened a window where the primary did not exist, which made
            // concurrent load-all style readers silently drop entries, e.g.
            // self-dev build requests "disappearing" from the queue.)
            #[cfg(unix)]
            {
                let _ = std::fs::remove_file(&bak_path);
                let _ = std::fs::hard_link(path, &bak_path);
            }
            // On Windows, rename fails when the destination exists, so the
            // primary must be moved away first; the brief missing window is
            // unavoidable without platform-specific replace APIs.
            #[cfg(not(unix))]
            {
                let _ = std::fs::remove_file(&bak_path);
                let _ = std::fs::rename(path, &bak_path);
            }
            if secret && bak_path.exists() {
                jcode_core::fs::set_permissions_owner_only(&bak_path)?;
            }
        }

        std::fs::rename(&tmp_path, path)?;
        if secret {
            jcode_core::fs::set_permissions_owner_only(path)?;
        }

        #[cfg(unix)]
        if durable
            && let Some(parent) = path.parent()
            && let Ok(dir) = std::fs::File::open(parent)
        {
            let _ = dir.sync_all();
        }

        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }

    result
}

#[cfg(test)]
mod atomic_write_tests;

pub enum StorageRecoveryEvent<'a> {
    CorruptPrimary {
        path: &'a Path,
        error: &'a serde_json::Error,
    },
    RecoveredFromBackup {
        backup_path: &'a Path,
    },
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    read_json_with_recovery_handler(path, |event| match event {
        StorageRecoveryEvent::CorruptPrimary { path, error } => {
            eprintln!(
                "Corrupt JSON at {}, trying backup: {}",
                path.display(),
                error
            );
        }
        StorageRecoveryEvent::RecoveredFromBackup { backup_path } => {
            eprintln!("Recovered from backup: {}", backup_path.display());
        }
    })
}

pub fn read_json_with_recovery_handler<T, F>(path: &Path, mut on_recovery: F) -> Result<T>
where
    T: DeserializeOwned,
    F: FnMut(StorageRecoveryEvent<'_>),
{
    let data = std::fs::read_to_string(path)?;
    match serde_json::from_str(&data) {
        Ok(val) => Ok(val),
        Err(e) => {
            let bak_path = path.with_extension("bak");
            if bak_path.exists() {
                on_recovery(StorageRecoveryEvent::CorruptPrimary { path, error: &e });
                let bak_data = std::fs::read_to_string(&bak_path)?;
                match serde_json::from_str(&bak_data) {
                    Ok(val) => {
                        on_recovery(StorageRecoveryEvent::RecoveredFromBackup {
                            backup_path: &bak_path,
                        });
                        let _ = std::fs::copy(&bak_path, path);
                        Ok(val)
                    }
                    Err(bak_err) => Err(anyhow::anyhow!(
                        "Corrupt JSON at {} ({}), backup also corrupt ({})",
                        path.display(),
                        e,
                        bak_err
                    )),
                }
            } else {
                Err(anyhow::anyhow!("Corrupt JSON at {}: {}", path.display(), e))
            }
        }
    }
}

/// Fast append of a single JSON value followed by a newline.
/// Intended for append-only journals where per-write fsync is not required.
///
/// The entire line (value + trailing newline) is serialized into one buffer
/// and appended with a single `write_all`. Streaming the serializer straight
/// into the file issued many small writes, so a concurrent reader (or a
/// process killed mid-append) could observe a torn half-line, and two
/// concurrent appenders could interleave fragments. A single `O_APPEND` write
/// of the complete line keeps each journal line intact.
pub fn append_json_line_fast<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }

    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(&line)?;
    Ok(())
}

#[cfg(all(test, windows))]
mod windows_hardening_tests {
    use super::*;

    #[test]
    fn first_path_starts_one_worker_and_repeated_paths_are_coalesced() {
        let mut state = SecretHardenState::default();
        let now = Instant::now();
        let directory = Path::new(r"C:\Users\test\.jcode");
        let file = directory.join("auth.json");

        assert!(state.enqueue(directory, true, now));
        assert!(!state.enqueue(directory, true, now));
        assert!(!state.enqueue(&file, false, now));
        assert!(state.worker_running);
        assert_eq!(state.pending_directories.len(), 1);
        assert_eq!(state.pending_files.len(), 1);
    }

    #[test]
    fn recently_attempted_paths_are_not_requeued() {
        let mut state = SecretHardenState::default();
        let attempted_at = Instant::now();
        let file = PathBuf::from(r"C:\Users\test\.jcode\auth.json");
        state
            .files
            .insert(file.clone(), SecretHardenAttempt::Succeeded(attempted_at));

        assert!(!state.enqueue(&file, false, attempted_at));
        assert!(!state.worker_running);
        assert!(state.pending_files.is_empty());
    }

    #[test]
    fn failed_paths_retry_after_shorter_backoff() {
        let mut state = SecretHardenState::default();
        let attempted_at = Instant::now();
        let file = PathBuf::from(r"C:\Users\test\.jcode\auth.json");
        state
            .files
            .insert(file.clone(), SecretHardenAttempt::Failed(attempted_at));

        assert!(!state.enqueue(&file, false, attempted_at));
        let retry_at = attempted_at + SECRET_HARDEN_FAILURE_BACKOFF;
        assert!(state.enqueue(&file, false, retry_at));
    }

    #[test]
    fn in_flight_paths_are_not_requeued() {
        let mut state = SecretHardenState::default();
        let now = Instant::now();
        let file = PathBuf::from(r"C:\Users\test\.jcode\auth.json");
        state
            .files
            .insert(file.clone(), SecretHardenAttempt::InFlight);

        assert!(!state.enqueue(&file, false, now));
        assert!(state.pending_files.is_empty());
    }
}

/// Touch a throttle/activity stamp file with a non-empty payload so its mtime
/// advances reliably on all filesystems (including Windows, where writing `b""`
/// truncates without issuing a `WriteFile` call).
pub fn touch_stamp(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, b"1")
}

#[cfg(test)]
mod env_file_tests {
    use super::*;

    #[test]
    fn only_cargo_harness_names_in_deps_count_as_tests() {
        assert!(!is_harness_exe(Path::new("/opt/deps/jcode")));
        assert!(!is_harness_exe(Path::new("/opt/deps/jcode-desktop")));
        assert!(!is_harness_exe(Path::new(
            "/t/debug/deps/jcode_base-0123456789ABCDEF"
        )));
        assert!(!is_harness_exe(Path::new(
            "/t/debug/jcode_base-0123456789abcdef"
        )));
        assert!(is_harness_exe(Path::new(
            "/t/debug/deps/jcode_base-0123456789abcdef"
        )));
        assert!(is_harness_exe(Path::new(
            "/t/debug/deps/jcode_base-0123456789abcdef.exe"
        )));
    }

    #[test]
    fn test_process_cannot_write_into_the_real_jcode_home() {
        assert!(is_test_process(), "cargo test harness must be detected");
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let probe = home
            .join(".jcode")
            .join(format!("test-write-guard-probe-{}", std::process::id()));
        let target = probe.join("auth.json");
        assert!(std::panic::catch_unwind(|| write_json_secret(&target, &1)).is_err());
        assert!(
            !probe.exists(),
            "the guard must trip before creating anything"
        );

        let temp = tempfile::tempdir().expect("temp dir");
        write_json(&temp.path().join("ok.json"), &1).expect("sandboxed writes still work");
    }

    #[test]
    fn jcode_dir_pin_survives_jcode_home_changes_on_its_thread() {
        let _guard = crate::test_jcode_home_lock();
        let temp = tempfile::tempdir().expect("temp dir");
        let (pinned, pin) = pin_jcode_dir().expect("pin");
        let previous = std::env::var_os("JCODE_HOME");
        jcode_core::env::set_var("JCODE_HOME", temp.path());
        let during = jcode_dir().expect("pinned dir");
        drop(pin);
        let after = jcode_dir().expect("unpinned dir");
        match previous {
            Some(value) => jcode_core::env::set_var("JCODE_HOME", value),
            None => jcode_core::env::remove_var("JCODE_HOME"),
        }
        assert_eq!(during, pinned);
        assert_eq!(after, temp.path());
    }

    #[test]
    fn explicit_pin_overrides_outer_pins_and_unpins_out_of_order() {
        let (a, b) = (PathBuf::from("/pin-a"), PathBuf::from("/pin-b"));
        let outer = pin_jcode_dir_to(a.clone());
        let inner = pin_jcode_dir_to(b.clone());
        assert_eq!(jcode_dir().unwrap(), b);
        assert_eq!(app_config_dir().unwrap(), b.join("config/jcode"));
        assert_eq!(
            pin_jcode_dir().unwrap().0,
            b,
            "a resolving pin keeps the innermost"
        );
        drop(outer);
        assert_eq!(jcode_dir().unwrap(), b);
        assert!(jcode_dir_is_pinned());
        drop(inner);
        assert!(!jcode_dir_is_pinned());
        assert_ne!(jcode_dir().unwrap(), a);
    }

    #[test]
    fn test_process_never_resolves_the_real_jcode_home() {
        let _guard = crate::test_jcode_home_lock();
        let previous = std::env::var_os("JCODE_HOME");
        let real = dirs::home_dir().map(|home| home.join(".jcode"));
        let mut resolved = Vec::new();
        for value in [None, real.clone()] {
            match &value {
                Some(path) => jcode_core::env::set_var("JCODE_HOME", path),
                None => jcode_core::env::remove_var("JCODE_HOME"),
            }
            resolved.push((
                jcode_dir().expect("jcode dir"),
                user_home_path(".claude/.credentials.json").expect("user path"),
                app_config_dir().expect("config dir"),
                running_with_sandboxed_home(),
            ));
        }
        match previous {
            Some(value) => jcode_core::env::set_var("JCODE_HOME", value),
            None => jcode_core::env::remove_var("JCODE_HOME"),
        }

        let temp_home = test_process_jcode_home();
        assert!(temp_home.is_dir());
        assert!(!inside_real_jcode_home(temp_home));
        for (dir, user_path, config, sandboxed) in resolved {
            assert_eq!(&dir, temp_home);
            assert!(user_path.starts_with(temp_home.join("external")));
            assert!(config.starts_with(temp_home));
            assert!(sandboxed, "the keychain must stay off limits to tests");
            if let Some(real) = &real {
                assert!(!dir.starts_with(real));
            }
        }
    }

    #[test]
    fn env_upsert_rejects_key_and_value_injection() {
        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("provider.env");

        assert!(upsert_env_file_value(&path, "SAFE_KEY", Some("safe-value")).is_ok());
        assert_eq!(
            std::fs::read_to_string(&path).expect("saved env"),
            "SAFE_KEY=safe-value\n"
        );
        assert!(upsert_env_file_value(&path, "SAFE_KEY\nINJECTED", Some("x")).is_err());
        assert!(upsert_env_file_value(&path, "SAFE_KEY", Some("x\nINJECTED=y")).is_err());
        assert!(upsert_env_file_value(&path, "BAD=KEY", Some("x")).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("unchanged env"),
            "SAFE_KEY=safe-value\n"
        );
    }

    #[test]
    fn touch_stamp_writes_non_empty_payload_and_updates_mtime() {
        let temp = tempfile::tempdir().expect("temp dir");
        let marker = temp.path().join("throttle.stamp");

        touch_stamp(&marker).expect("touch stamp");
        let data = std::fs::read(&marker).expect("read stamp");
        assert!(!data.is_empty(), "stamp payload must be non-empty");

        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&marker)
            .and_then(|file| file.set_modified(past))
            .expect("backdate stamp");
        let old_mtime = std::fs::metadata(&marker)
            .and_then(|meta| meta.modified())
            .expect("old mtime");

        touch_stamp(&marker).expect("re-touch stamp");
        let new_mtime = std::fs::metadata(&marker)
            .and_then(|meta| meta.modified())
            .expect("new mtime");
        assert!(
            new_mtime > old_mtime,
            "expected mtime to advance after touch_stamp (old={old_mtime:?}, new={new_mtime:?})"
        );
    }
}
