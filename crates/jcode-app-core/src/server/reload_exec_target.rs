// Purpose: Pin the launch payload and choose a reload executable across managed and local release channels.
// Invariants: Honor managed selection, compare resolved payload times and avoid re-executing a missing binary.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_exec_target.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/logging.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_exec_target.rs
// ├── crates/jcode-app-core/src/server/deleted_suffix_tests.rs
// ├── crates/jcode-app-core/src/server/newest_reload_candidate_integration_tests.rs
// ├── crates/jcode-app-core/src/server/pick_newest_candidate_tests.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_target_tests.rs
// └── crates/jcode-app-core/src/server/util.rs
//! Selection of the reload executable with downgrade protection.

use crate::build;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
/// Capability marker. `jcode cloud runtime reload` greps the running daemon's
/// executable for it to decide whether an in-place session-preserving handoff
/// will land on the managed selection, or whether only a restart can.
pub const MANAGED_CLOUD_LIVE_RELOAD_MARKER: &str = "jcode-managed-cloud-live-reload-v1";

/// Launcher link the managed cloud updater repoints at the selected runtime.
pub(crate) const MANAGED_CLOUD_LAUNCHER: &str = "/opt/jcode-cloud/jcode";
const MANAGED_CLOUD_RELEASES: &str = "/opt/jcode-cloud/releases/";

fn managed_cloud_reload_target(running: Option<&Path>) -> Option<(PathBuf, &'static str)> {
    managed_cloud_reload_target_in(
        running,
        Path::new(MANAGED_CLOUD_LAUNCHER),
        MANAGED_CLOUD_RELEASES,
    )
}

pub(super) fn managed_cloud_reload_target_in(
    running: Option<&Path>,
    launcher: &Path,
    releases_prefix: &str,
) -> Option<(PathBuf, &'static str)> {
    let running = running?.to_str()?;
    if !running.starts_with(releases_prefix) {
        return None;
    }
    // Exec the resolved release, not the link, so the new process pins the
    // runtime it actually started from even if the link moves again.
    let Ok(target) = std::fs::canonicalize(launcher) else {
        return None;
    };
    target.is_file().then_some((target, "managed-cloud"))
}

fn binary_mtime(path: &Path) -> Option<std::time::SystemTime> {
    match std::fs::metadata(path).and_then(|m| m.modified()) {
        Ok(time) => Some(time),
        Err(error) => {
            crate::logging::debug(&format!(
                "Cannot read mtime for {}: {error}",
                path.display()
            ));
            None
        }
    }
}

/// Pick the newest reload candidate across BOTH self-dev flavors.
///
/// The session's own flavor (`is_selfdev_session`) is evaluated first so it wins
/// any exact-mtime tie, preserving self-dev semantics: a deliberately-pinned
/// self-dev `shared-server` build is honored whenever it is at least as fresh as
/// the other flavor's candidate. The other flavor only wins when it is
/// *strictly newer*, which is exactly the situation that makes
/// `server_has_newer_binary` report an update (e.g. `/update` installed a newer
/// release while the self-dev pin stayed on an older build).
pub(super) fn newest_reload_candidate(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    let ordered = [
        server_update_candidate(is_selfdev_session),
        server_update_candidate(!is_selfdev_session),
    ];
    let with_mtimes = ordered.into_iter().flatten().map(|candidate| {
        // Compare payloads, not release wrapper scripts (whose mtimes carry no
        // version information). Dedup also happens on the payload so a wrapper
        // and its payload never count as two distinct candidates.
        let canonical = build::resolve_binary_payload(&candidate.0);
        let mtime = binary_mtime(canonical.as_path());
        (candidate, canonical, mtime)
    });
    pick_newest_candidate(with_mtimes)
}

/// Pure, order-sensitive "newest candidate" selection used by
/// [`newest_reload_candidate`]. Candidates are provided in *preference order*
/// (the session's own flavor first). A later candidate only displaces an earlier
/// one when it is provably, strictly newer by mtime, so equal/unknown mtimes
/// never demote the higher-preference flavor (protecting a self-dev pin on a
/// tie). Canonical-path duplicates are collapsed to the first occurrence.
pub(super) fn pick_newest_candidate(
    candidates: impl IntoIterator<
        Item = (
            (PathBuf, &'static str),
            PathBuf,
            Option<std::time::SystemTime>,
        ),
    >,
) -> Option<(PathBuf, &'static str)> {
    let mut best: Option<((PathBuf, &'static str), Option<std::time::SystemTime>)> = None;
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (candidate, canonical, mtime) in candidates {
        if !seen.insert(canonical) {
            continue;
        }
        let replace = match (&best, mtime) {
            (None, _) => true,
            (Some((_, Some(best_mtime))), Some(new_mtime)) => new_mtime > *best_mtime,
            (Some((_, None)), Some(_)) => true,
            (Some(_), None) => false,
        };
        if replace {
            best = Some((candidate, mtime));
        }
    }
    best.map(|(candidate, _)| candidate)
}

#[derive(Debug)]
pub(super) enum ReloadTargetDecision {
    UseCandidate((PathBuf, &'static str)),
    DowngradeBlockedUseCurrent((PathBuf, &'static str)),
    DowngradeUnverifiable((PathBuf, &'static str)),
}

/// Pure no-downgrade decision used by [`reload_exec_target`]. A candidate is
/// accepted unless it is strictly older than (or not provably as new as) the
/// running executable, in which case we prefer re-execing the current binary.
pub(super) fn guarded_reload_target(
    candidate: (PathBuf, &'static str),
    candidate_canonical: &Path,
    current_exe: Option<&Path>,
    current_canonical: Option<&Path>,
    current_mtime: Option<std::time::SystemTime>,
    candidate_mtime: Option<std::time::SystemTime>,
) -> ReloadTargetDecision {
    // Reloading into the same binary is always fine; no version question.
    if current_canonical == Some(candidate_canonical) {
        return ReloadTargetDecision::UseCandidate(candidate);
    }

    let candidate_is_strictly_older = match (current_mtime, candidate_mtime) {
        (Some(current), Some(cand)) => cand < current,
        // Unknown mtimes: be conservative and treat as a potential downgrade so
        // we never silently swap to an unverifiable binary on a forced reload.
        _ => true,
    };

    if !candidate_is_strictly_older {
        return ReloadTargetDecision::UseCandidate(candidate);
    }

    match current_exe {
        Some(current_exe) => ReloadTargetDecision::DowngradeBlockedUseCurrent((
            current_exe.to_path_buf(),
            "current-exe (downgrade-guard)",
        )),
        None => ReloadTargetDecision::DowngradeUnverifiable(candidate),
    }
}

/// Strip the Linux `/proc/self/exe` " (deleted)" marker that appears when the
/// running binary has been unlinked or replaced in place. The marker is part of
/// the readlink target, not the real filename, so removing it recovers the path
/// that may now point at the freshly written replacement binary.
pub(super) fn strip_deleted_suffix(path: PathBuf) -> PathBuf {
    const DELETED_MARKER: &str = " (deleted)";
    if let Some(stripped) = path.to_str().and_then(|s| s.strip_suffix(DELETED_MARKER)) {
        return PathBuf::from(stripped);
    }
    path
}

/// The real file this process was started from.
///
/// On macOS `current_exe()` returns the path the process was launched by,
/// symlinks included. The shared server is started through a channel link
/// (`builds/stable/jcode`), and installing a new build repoints that link. From
/// then on `current_exe()` resolves to the *new* binary, so every reload check
/// concluded the server already ran the newest build and `jcode server reload`
/// was skipped forever. The executable entry point pins the path before CLI
/// startup and asynchronous provider initialization can race with an install.
pub(crate) fn running_server_binary() -> Option<PathBuf> {
    static RUNNING: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    pin_launch_path(&RUNNING, || match std::env::current_exe() {
        Ok(exe) => Some(exe),
        Err(error) => {
            crate::logging::warn(&format!("cannot identify running server binary: {error}"));
            None
        }
    })
}

pub(super) fn pin_launch_path(
    cache: &std::sync::OnceLock<Option<PathBuf>>,
    launch_path: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    cache
        .get_or_init(|| {
            launch_path().map(resolve_launch_path).filter(|resolved| {
                if build::is_dynamic_loader_path(resolved) {
                    crate::logging::warn(&format!("running server binary resolved to dynamic loader {resolved:?}; suppressing mtime-based update checks"));
                    false
                } else {
                    true
                }
            })
        })
        .clone()
}

/// Follow channel symlinks in a launch path to the file it points at now.
pub(super) fn resolve_launch_path(exe: PathBuf) -> PathBuf {
    let exe = strip_deleted_suffix(exe);
    std::fs::canonicalize(&exe).unwrap_or(exe)
}

pub(crate) fn server_update_candidate(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    build::shared_server_update_candidate(is_selfdev_session)
}

/// Resolve the binary the reload should actually exec into, with a hard
/// no-downgrade guard.
///
/// `server_update_candidate` can legitimately return an *older* binary (e.g. a
/// `shared-server` channel that an update never advanced, or a leftover self-dev
/// promotion synced from another machine). A forced reload bypasses
/// `server_has_newer_binary`, so without this guard it would silently exec into
/// that older binary and downgrade every connected client.
///
/// We never block a same-or-newer candidate (so self-dev builds, which are
/// freshly written and therefore newer by mtime, still apply). When the
/// candidate is *strictly older* than the running executable we refuse it and
/// re-exec into the current executable instead: same code, fresh process and
/// socket handoff, but no downgrade. Any mtime uncertainty is treated as "do
/// not downgrade".
///
/// Crucially, the candidate is the *newest* reload candidate across BOTH
/// self-dev flavors, not just the one matching `is_selfdev_session`. This keeps
/// the reload target consistent with `server_has_newer_binary`, which also scans
/// both flavors. Without this, a self-dev/canary daemon whose `shared-server`
/// channel is pinned to an *old* self-dev build would advertise
/// `server_has_update = true` (the normal-flavor probe self-heals to the freshly
/// installed release) yet reload into that same old pinned build -> the server
/// reports an update it can never apply, so the client upgrades while the server
/// stays stale and the auto-reload loops until it is suppressed. Selecting the
/// newest candidate across flavors still preserves a deliberately-pinned self-dev
/// build whenever that build is the freshest one on disk (the case the pin is
/// meant to protect).
fn reload_exec_target(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    // A managed Jcode Cloud daemon runs from an immutable release directory and
    // its runtime is selected by the root-owned updater through one launcher
    // link. That selection is authoritative (a pin may deliberately downgrade),
    // so reload follows it instead of the self-dev/stable channels in ~/.jcode.
    if let Some(target) = managed_cloud_reload_target(running_server_binary().as_deref()) {
        crate::logging::info(&format!(
            "{MANAGED_CLOUD_LIVE_RELOAD_MARKER}: exec target {:?}",
            target.0
        ));
        return Some(target);
    }
    let candidate = newest_reload_candidate(is_selfdev_session)?;
    // On Linux a self-dev rebuild rewrites the running binary in place (a dirty
    // build reuses the same `versions/<hash>` path), which unlinks the running
    // inode. `current_exe()` then resolves `/proc/self/exe` to a path with a
    // trailing " (deleted)" marker that is NOT a real file. If we keep that
    // marker we (a) fail the "same binary" fast-path below, (b) read no mtime so
    // the freshly-built candidate looks like a downgrade, and (c) fall back to
    // re-execing the bogus " (deleted)" path, which does not exist -> the server
    // exits without a replacement and strands every connected client. Strip the
    // marker so we compare against (and can re-exec) the real on-disk path.
    let current_exe = running_server_binary();

    // Identity/mtime comparisons must look through release wrapper scripts to
    // the payload that actually runs (see `build::resolve_binary_payload`):
    // the running exe is the `.bin` payload while channel candidates are tiny
    // wrapper scripts, and comparing wrapper-vs-payload mtimes turned every
    // release install into a phantom "downgrade"/"update". The exec target
    // stays the original candidate path (the wrapper), which is what sets up
    // `LD_LIBRARY_PATH` correctly.
    let candidate_canonical = build::resolve_binary_payload(&candidate.0);
    let current_canonical = current_exe
        .as_ref()
        .map(|p| build::resolve_binary_payload(p));

    let current_mtime = current_canonical.as_deref().and_then(binary_mtime);
    let candidate_mtime = binary_mtime(candidate_canonical.as_path());

    match guarded_reload_target(
        candidate.clone(),
        candidate_canonical.as_path(),
        current_exe.as_deref(),
        current_canonical.as_deref(),
        current_mtime,
        candidate_mtime,
    ) {
        ReloadTargetDecision::UseCandidate(target) => Some(target),
        ReloadTargetDecision::DowngradeBlockedUseCurrent(target) => {
            // Never strand clients by re-execing a binary that is gone from disk.
            // If the running exe was unlinked (e.g. an in-place rebuild) but the
            // candidate still exists, prefer the candidate over refusing to
            // reload. The candidate may be older, but a live downgrade beats a
            // dead server with no replacement.
            if !target.0.exists() && candidate_canonical.exists() {
                crate::logging::warn(&format!(
                    "reload downgrade guard: current binary {:?} is missing on disk; falling back to candidate {:?} to avoid stranding clients",
                    target.0, candidate.0,
                ));
                return Some(candidate);
            }
            crate::logging::warn(&format!(
                "reload downgrade guard: refusing to exec into older candidate; re-execing current binary {:?} instead",
                target.0,
            ));
            Some(target)
        }
        ReloadTargetDecision::DowngradeUnverifiable(target) => {
            crate::logging::warn(&format!(
                "reload downgrade guard: older candidate {:?} detected but current exe is unavailable; proceeding with candidate",
                target.0,
            ));
            Some(target)
        }
    }
}

/// The reload target, or the running build when that one cannot be started.
/// The caller asks before it stops anything: once the sessions are stopped and
/// the sockets gone, a build that does not run leaves nobody to serve them.
pub(crate) async fn startable_reload_target(
    is_selfdev_session: bool,
) -> Option<(PathBuf, &'static str)> {
    let (target, label) = reload_exec_target(is_selfdev_session)?;
    let Some(reason) = start_failure(&target).await else {
        return Some((target, label));
    };
    let running = running_server_binary().filter(|running| {
        build::resolve_binary_payload(running) != build::resolve_binary_payload(&target)
    });
    let Some(running) = running else {
        return Some((target, label));
    };
    crate::logging::error(&format!(
        "Reload target {target:?} cannot be started ({reason}); restarting {running:?} instead"
    ));
    // The label also decides which launch flags are passed on.
    Some((running, label))
}

/// Why `binary` cannot run, if that is certain. A slow answer is no failure.
async fn start_failure(binary: &Path) -> Option<String> {
    let mut probe = jcode_env::tokio_command(binary);
    probe
        .args(["--no-update", "version", "--json"])
        .env("JCODE_NON_INTERACTIVE", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(std::time::Duration::from_secs(20), probe.status()).await {
        Ok(Ok(status)) if !status.success() => Some(status.to_string()),
        Ok(Err(error)) => Some(error.to_string()),
        _ => None,
    }
}
