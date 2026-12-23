// Purpose: Reap inherited processes and stop children registered for cleanup before daemon replacement.
// Invariants: Limit the inherited reaper to its startup snapshot and recheck ownership before signaling registered children.
// Outbound module/file tree:
// crates/jcode-base/src/inherited_children.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// └── external: libc [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/inherited_children.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mcp/client/stdio.rs
// └── crates/jcode-provider-antigravity-runtime/src/transport.rs
//! Reap child processes inherited across an `exec` reload.
//!
//! The daemon reloads itself with `exec`, which keeps the PID. Children the
//! previous image spawned (MCP servers, power-inhibit helpers, shell tools)
//! stay our children, but the new image holds no `Child` handle for them. Their
//! pipes are close-on-exec, so most exit right after the reload and then sit
//! as zombies forever because nobody calls `waitpid`. Over a day of self-dev
//! reloads that reached hundreds of zombie `npm`/`node` entries.
//!
//! Only PIDs present at startup are touched. Children spawned by this image
//! are owned by tokio/std handles, and reaping them here would steal their
//! exit status. An inherited PID cannot be reused while it is unreaped, so the
//! snapshot stays accurate until we reap it.

/// Environment marker set on MCP stdio children so a fresh image can tell
/// leaked MCP servers (safe to kill: the new image reconnects its own) apart
/// from detached work that is meant to outlive a reload.
pub const MCP_CHILD_MARKER_ENV: &str = "JCODE_MCP_CHILD";

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use std::collections::HashSet;
    use std::time::Duration;

    const REAP_INTERVAL: Duration = Duration::from_secs(30);

    #[cfg(target_os = "macos")]
    fn children_of(pid: u32) -> HashSet<i32> {
        let mut pids = vec![0 as libc::pid_t; 8192];
        let size = std::mem::size_of_val(pids.as_slice()) as libc::c_int;
        // SAFETY: the buffer is valid for `size` bytes; the call returns a PID count.
        let count =
            unsafe { libc::proc_listchildpids(pid as libc::pid_t, pids.as_mut_ptr().cast(), size) };
        pids.truncate(count.max(0) as usize);
        pids.into_iter().filter(|&pid| pid > 0).collect()
    }

    #[cfg(target_os = "linux")]
    fn children_of(pid: u32) -> HashSet<i32> {
        let mut out = HashSet::new();
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            return out;
        };
        for task in tasks.flatten() {
            let path = task.path().join("children");
            if let Ok(text) = std::fs::read_to_string(path) {
                out.extend(
                    text.split_whitespace()
                        .filter_map(|p| match p.parse::<i32>() {
                            Ok(pid) => Some(pid),
                            Err(error) => {
                                crate::logging::info(&format!(
                                    "Invalid inherited PID {p}: {error}"
                                ));
                                None
                            }
                        }),
                );
            }
        }
        out
    }

    // shortcut: macOS only reaps; reading another process's environment needs
    // KERN_PROCARGS2. Stale MCP servers still exit once their pipes close.
    #[cfg(target_os = "macos")]
    fn has_mcp_marker(_pid: i32) -> bool {
        false
    }

    #[cfg(target_os = "linux")]
    fn has_mcp_marker(pid: i32) -> bool {
        let Ok(environ) = std::fs::read(format!("/proc/{pid}/environ")) else {
            return false;
        };
        let needle = format!("{}=", super::MCP_CHILD_MARKER_ENV);
        environ
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(needle.as_bytes()))
    }

    /// Reap whatever has exited. Returns the PIDs still alive.
    fn reap(pids: &mut HashSet<i32>) {
        pids.retain(|&pid| {
            // A PID we inherited and nobody else owns. Errors mean it is gone.
            matches!(jcode_sys::waitpid_nohang(pid), Ok(None))
        });
    }

    pub fn start() {
        let mut inherited = children_of(std::process::id());
        if inherited.is_empty() {
            return;
        }
        let mut killed = 0usize;
        for &pid in &inherited {
            if has_mcp_marker(pid) {
                // MCP children run in their own process group (see mcp client),
                // so this also stops `npx` wrappers' node grandchildren.
                // SAFETY: signalling a process group we created.
                let group = jcode_sys::kill(-pid, libc::SIGKILL);
                let child = jcode_sys::kill(pid, libc::SIGKILL);
                if group.is_ok() || child.is_ok() {
                    killed += 1;
                }
                for error in [group, child].into_iter().filter_map(Result::err) {
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        crate::logging::warn(&format!(
                            "Could not signal inherited MCP process: {error}"
                        ));
                    }
                }
            }
        }
        let before = inherited.len();
        reap(&mut inherited);
        crate::logging::info(&format!(
            "inherited_children: {before} inherited, killed {killed} stale MCP servers, reaped {}",
            before - inherited.len()
        ));
        if inherited.is_empty() {
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("jcode-inherited-reaper".to_string())
            .spawn(move || {
                while !inherited.is_empty() {
                    std::thread::sleep(REAP_INTERVAL);
                    reap(&mut inherited);
                }
            })
        {
            crate::logging::info(&format!("Unable to start inherited child reaper: {error}"));
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn reaps_exited_inherited_child() {
            let child = jcode_env::command("true").spawn().unwrap();
            let pid = child.id() as i32;
            std::mem::forget(child);
            std::thread::sleep(std::time::Duration::from_millis(200));
            let mut set = std::collections::HashSet::from([pid]);
            assert!(super::children_of(std::process::id()).contains(&pid));
            super::reap(&mut set);
            assert!(set.is_empty());
            assert!(!super::children_of(std::process::id()).contains(&pid));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn detects_mcp_marker() {
            let mut child = jcode_env::command("sleep")
                .arg("5")
                .env(super::super::MCP_CHILD_MARKER_ENV, "x")
                .spawn()
                .unwrap();
            let mut plain = jcode_env::command("sleep").arg("5").spawn().unwrap();
            // Some process launchers return before the final image's environ is
            // visible through procfs. Wait for the observable marker, not a
            // fixed startup delay, and retain diagnostics on a real failure.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !super::has_mcp_marker(child.id() as i32) {
                if std::time::Instant::now() >= deadline {
                    let environ = std::fs::read(format!("/proc/{}/environ", child.id()))
                        .map(|bytes| format!("read {} bytes without marker", bytes.len()));
                    child.kill().unwrap();
                    child.wait().unwrap();
                    plain.kill().unwrap();
                    plain.wait().unwrap();
                    panic!("MCP marker did not become visible: {environ:?}");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!super::has_mcp_marker(plain.id() as i32));
            assert!(super::children_of(std::process::id()).contains(&(child.id() as i32)));
            let _ = child.kill();
            let _ = plain.kill();
            let _ = child.wait();
            let _ = plain.wait();
        }
    }
}

/// Provider agent children (Claude Code, Antigravity ACP) that must not
/// outlive an `exec` reload. Mid-turn, such a child ignores its closed stdin
/// and keeps acting for the session while the new image starts a second one.
static RELOAD_STOPPED_CHILDREN: std::sync::Mutex<std::collections::BTreeSet<i32>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Keeps a child on the stop-before-reload list until dropped. Spawn the
/// child with `process_group(0)` so its tool subprocesses stop with it.
pub struct ReloadStopGuard(i32);

impl Drop for ReloadStopGuard {
    fn drop(&mut self) {
        RELOAD_STOPPED_CHILDREN
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
    }
}

/// Register a provider child to be stopped before the daemon execs a reload.
pub fn stop_before_reload(pid: Option<u32>) -> Option<ReloadStopGuard> {
    let Ok(pid) = i32::try_from(pid?) else {
        return None;
    };
    RELOAD_STOPPED_CHILDREN
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(pid);
    Some(ReloadStopGuard(pid))
}

/// SIGTERM every registered provider child's process group, SIGKILL what is
/// left after `grace`. Call right before `exec`: it reaps the children itself,
/// so their tokio handles must not be used afterwards. Returns how many were
/// still running.
pub fn stop_registered_children_before_exec(grace: std::time::Duration) -> usize {
    let pids = std::mem::take(
        &mut *RELOAD_STOPPED_CHILDREN
            .lock()
            .unwrap_or_else(|p| p.into_inner()),
    );
    #[cfg(unix)]
    {
        // waitpid == 0 means still running and still ours, so the PID is not
        // reused; anything else (exited, reaped by tokio) is left alone.
        let running = |pid: i32| {
            let mut status = 0;
            // SAFETY: non-blocking wait on a PID this process spawned.
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) == 0 }
        };
        let signal = |pid: i32, sig: libc::c_int| {
            // Both attempts matter: the child may not lead its process group.
            for target in [-pid, pid] {
                if let Err(error) = jcode_sys::kill(target, sig)
                    && error.raw_os_error() != Some(libc::ESRCH)
                {
                    crate::logging::warn(&format!(
                        "Could not signal owned child {target}: {error}"
                    ));
                }
            }
        };
        let mut live: Vec<i32> = pids.into_iter().filter(|&pid| running(pid)).collect();
        let stopped = live.len();
        live.iter().for_each(|&pid| signal(pid, libc::SIGTERM));
        let deadline = std::time::Instant::now() + grace;
        while !live.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
            live.retain(|&pid| running(pid));
        }
        live.iter().for_each(|&pid| signal(pid, libc::SIGKILL));
        // Reap them so they are not inherited as zombies.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while !live.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
            live.retain(|&pid| running(pid));
        }
        stopped
    }
    #[cfg(not(unix))]
    {
        // shortcut: Windows reloads do not exec in place, so children die with the process.
        pids.len()
    }
}

#[cfg(all(test, unix))]
mod reload_stop_tests {
    use std::os::unix::process::CommandExt;

    #[test]
    fn stops_a_child_that_ignores_sigterm_and_its_group() {
        // The shell ignores SIGTERM (like a mid-turn agent); its `sleep`s are the
        // tool subprocesses that must stop with it.
        let child = jcode_env::command("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 0.1; done"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        std::mem::forget(child);
        let guard = super::stop_before_reload(Some(pid));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let stopped =
            super::stop_registered_children_before_exec(std::time::Duration::from_millis(300));
        assert_eq!(stopped, 1);
        // Reaped: the PID is no longer our child, and its group is gone.
        assert!(jcode_sys::waitpid_nohang(pid as i32).is_err());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while jcode_sys::kill_group(pid as i32, 0).is_ok() {
            assert!(
                std::time::Instant::now() < deadline,
                "process group survived"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(guard);
        assert!(super::RELOAD_STOPPED_CHILDREN.lock().unwrap().is_empty());
    }
}

/// Kill stale MCP servers and reap exited children inherited from a previous
/// process image. Call once at daemon startup, before spawning anything.
pub fn start() {
    // Idempotent: process startup calls this for every mode (clients exec
    // reload too), and the server calls it again. A second snapshot taken
    // after this image spawned children would steal their exit statuses.
    static ONCE: std::sync::Once = std::sync::Once::new();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    ONCE.call_once(imp::start);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    ONCE.call_once(|| {});
}
