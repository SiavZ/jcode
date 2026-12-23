// Purpose: Start the macOS menu bar helper and find helpers that are already running.
// Invariants: A sandboxed process never starts the helper.
// Outbound module/file tree:
// src/cli/commands/menubar/helper_process.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── src/cli/commands/menubar/sandbox.rs
#[cfg(target_os = "macos")]
use super::sandbox::{global_menubar_dir, running_in_menubar_sandbox};

/// Ensure a single background `jcode menubar` helper is running on macOS so the
/// session-count indicator shows up automatically for every macOS user without
/// them needing to run `jcode menubar` by hand.
///
/// This is a best-effort, fire-and-forget singleton: it records the helper's
/// PID in the *global* `~/.jcode/menubar.pid` (see [`global_menubar_dir`]) and
/// only spawns a new detached process when no live helper is already running.
/// Failures are silently ignored so they never disrupt normal session startup.
///
/// The macOS menu bar is a single per-login-session resource, so this guards
/// hard against sandboxed jcode processes (tests, self-dev, onboarding) ever
/// spawning a helper: each such process runs with a throwaway `$JCODE_HOME`,
/// and without this guard every distinct sandbox home spawned its own helper
/// and drew its own duplicate status item into the one real menu bar.
#[cfg(target_os = "macos")]
pub fn ensure_menubar_helper_running() {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    // Allow users to opt out entirely.
    if jcode_env::var_os("JCODE_NO_MENUBAR").is_some() || !menubar_enabled_in_config() {
        return;
    }

    // Sandboxed jcode (tests / self-dev / onboarding, anything with a throwaway
    // `$JCODE_HOME`) must never manage the real user's global menu bar.
    if running_in_menubar_sandbox() {
        return;
    }

    let Some(dir) = global_menubar_dir() else {
        return;
    };
    let pid_path = dir.join("menubar.pid");

    // Keep writing the PID for older clients, but never trust it as proof
    // of a live helper: macOS can reuse it after a restart or OS update.
    // Legacy helpers: older jcode builds anchored the singleton lock to
    // `$HOME`/`$JCODE_HOME`, so a helper started under an overridden HOME holds
    // a different lock and pid file than ours. Another process's environment is
    // not reliably readable without private APIs, so we never kill them. The
    // mitigation is: a normal launch never starts a second helper while any
    // other `jcode menubar` process of this user is alive. Once the legacy
    // helper exits (quit from its menu, logout), the next launch starts the
    // single global one.
    if other_menubar_helper_alive() {
        return;
    }

    let Ok(exe) = std::env::current_exe() else {
        return;
    };

    let mut command = jcode_env::command(exe);
    command
        .arg("menubar")
        .env("JCODE_NO_MENUBAR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Detach from the parent's process group so the helper outlives this session.
    // SAFETY: the hook only calls the async-signal-safe setsid wrapper.
    unsafe {
        command.pre_exec(jcode_sys::setsid);
    }

    if let Ok(child) = command.spawn() {
        let _ = std::fs::write(&pid_path, child.id().to_string());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_menubar_helper_running() {}

/// `[menubar] enabled` from config. The helper itself is spawned with
/// `JCODE_NO_MENUBAR=1` (so it never recursively spawns), so the config value
/// is the only opt-out it can observe while running.
#[cfg(target_os = "macos")]
pub(super) fn menubar_enabled_in_config() -> bool {
    crate::config::config().menubar.enabled
}

/// True when another process of this uid looks like a `jcode menubar` helper.
#[cfg(target_os = "macos")]
fn other_menubar_helper_alive() -> bool {
    !live_menubar_helper_pids().is_empty()
}

#[cfg(target_os = "macos")]
pub(super) fn live_menubar_helper_pids() -> Vec<u32> {
    let uid = jcode_sys::getuid();
    let Ok(output) = jcode_env::command("/bin/ps")
        .args(["-U", &uid.to_string(), "-o", "pid="])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    menubar_helper_pids(
        &String::from_utf8_lossy(&output.stdout),
        std::process::id(),
        process_args,
    )
}

/// Read macOS's NUL-delimited executable and argv record, not ps's lossy text.
#[cfg(target_os = "macos")]
fn process_args(pid: u32) -> Option<Vec<u8>> {
    let pid = i32::try_from(pid).ok()?;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = 0;
    // SAFETY: the MIB and length pointers are valid and no data is written yet.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let mut bytes = vec![0u8; size];
    // SAFETY: bytes has size writable bytes, and sysctl updates size to the used length.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    if size > bytes.len() {
        return None;
    }
    bytes.truncate(size);
    Some(bytes)
}

/// Enumerate only uid-scoped PIDs and inspect each candidate's preserved argv.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn menubar_helper_pids(
    ps_output: &str,
    self_pid: u32,
    mut read_args: impl FnMut(u32) -> Option<Vec<u8>>,
) -> Vec<u32> {
    ps_output
        .lines()
        .filter_map(|line| {
            let pid = line.trim().parse::<u32>().ok()?;
            if pid == self_pid || pid == 0 {
                return None;
            }
            is_menubar_process_args(&read_args(pid)?).then_some(pid)
        })
        .collect()
}

/// KERN_PROCARGS2 starts with native argc, an executable path, padding, then
/// NUL-terminated argv and environment. Only exactly two argv entries qualify.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn is_menubar_process_args(bytes: &[u8]) -> bool {
    let Some(argc) = bytes
        .get(..4)
        .and_then(|value| value.try_into().ok())
        .map(i32::from_ne_bytes)
    else {
        return false;
    };
    if argc != 2 {
        return false;
    }
    let mut rest = &bytes[4..];
    let Some(exe_end) = rest.iter().position(|&byte| byte == 0) else {
        return false;
    };
    let exe = &rest[..exe_end];
    let name = exe.rsplit(|&byte| byte == b'/').next().unwrap_or_default();
    if !name.starts_with(b"jcode") {
        return false;
    }
    rest = &rest[exe_end..];
    rest = &rest[rest.iter().take_while(|&&byte| byte == 0).count()..];
    let Some(argv0_end) = rest.iter().position(|&byte| byte == 0) else {
        return false;
    };
    rest = &rest[argv0_end + 1..];
    let Some(arg_end) = rest.iter().position(|&byte| byte == 0) else {
        return false;
    };
    &rest[..arg_end] == b"menubar"
}
