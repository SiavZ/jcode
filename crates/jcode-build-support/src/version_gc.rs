// Purpose: Run age-based housekeeping for unreferenced installed builds on idle opportunities.
// Invariants: Skip contention, protect running and rollback versions and mark the daily pass only after successful pruning.
// Outbound module/file tree:
// crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/overlay_tests.rs
// └── crates/jcode-build-support/src/tests.rs
//! Garbage collection for `builds/versions/<version>/`.
//!
//! Every self-dev build, local release install, and update writes a new
//! immutable binary directory (roughly 400 MB each) and nothing used to remove
//! old ones. This keeps every version that is still referenced or running,
//! plus the most recently installed few for rollback, and deletes the rest.

use crate::{
    BuildManifest, builds_dir, read_current_version, read_shared_server_version,
    read_stable_version,
};
use anyhow::Result;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Unreferenced versions kept for rollback, newest first.
pub const DEFAULT_KEEP_RECENT_VERSIONS: usize = 5;

/// Retain newly installed versions for rollback convenience. Publication safety
/// comes from the store lock, never from this age threshold.
const MIN_VERSION_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Override how many unreferenced versions to keep. `0` disables cleanup.
pub const KEEP_VERSIONS_ENV: &str = "JCODE_KEEP_BUILD_VERSIONS";

const PRUNE_INTERVAL_SECS: u64 = 24 * 60 * 60;
const PRUNE_MARKER: &str = "versions-prune.stamp";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VersionPruneReport {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

fn keep_recent_from_env() -> Option<usize> {
    let keep = jcode_env::var(KEEP_VERSIONS_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_KEEP_RECENT_VERSIONS);
    (keep > 0).then_some(keep)
}

/// Versions that must never be removed: active channels, the build manifest's
/// canary/stable/pending-activation rollback targets.
fn protected_versions() -> Result<HashSet<String>> {
    let mut protected = HashSet::new();
    for version in [
        read_current_version(),
        read_stable_version(),
        read_shared_server_version(),
    ]
    .into_iter()
    .flatten()
    .flatten()
    {
        protected.insert(version);
    }
    if let Ok(dir) = builds_dir() {
        for channel in ["current", "stable", "shared-server", "canary"] {
            if let Some(version) = channel_target_version(&dir.join(channel)) {
                protected.insert(version);
            }
        }
    }
    let manifest = BuildManifest::load_for_pruning()?;
    {
        protected.extend(manifest.stable.clone());
        protected.extend(manifest.canary.clone());
        if let Some(pending) = manifest.pending_activation.as_ref() {
            protected.insert(pending.new_version.clone());
            protected.extend(pending.previous_current_version.clone());
            protected.extend(pending.previous_shared_server_version.clone());
        }
    }
    Ok(protected)
}

/// Resolve `<channel>/jcode -> versions/<v>/jcode` to `<v>`.
fn channel_target_version(channel_dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(channel_dir).ok()?;
    for entry in entries.flatten() {
        if let Ok(target) = std::fs::read_link(entry.path())
            && let Some(version) = version_from_binary_path(&target)
        {
            return Some(version);
        }
    }
    None
}

fn version_from_binary_path(path: &Path) -> Option<String> {
    let mut components = path.components().rev();
    components.next()?; // binary file name
    let version = components.next()?.as_os_str().to_str()?.to_string();
    let parent = components.next()?.as_os_str();
    (parent == "versions").then_some(version)
}

/// Remove old unreferenced version directories. Best-effort, rate limited to
/// one pass per day per machine, safe to call from a startup thread.
pub fn prune_old_versions() {
    let Some(keep_recent) = keep_recent_from_env() else {
        return;
    };
    let Ok(dir) = builds_dir() else {
        return;
    };
    // Idle housekeeping never waits for an in-flight publication. Do not mark
    // a contended pass complete, so the next idle opportunity can retry.
    let Ok(_store_lock) = crate::store_lock::acquire_build_store_lock_nonblocking() else {
        return;
    };
    if !prune_due(&dir) {
        return;
    }
    let Some(running) = crate::prune::running_executable_ids() else {
        return;
    };
    let Ok(mut protected) = protected_versions() else {
        return;
    };
    let Ok(rollback) = crate::prune::ghe_backup_versions(&dir.join("versions")) else {
        return;
    };
    protected.extend(rollback);
    if let Ok(entries) = std::fs::read_dir(dir.join("versions")) {
        for entry in entries.flatten() {
            if crate::prune::contains_running_file(&entry.path(), &running) {
                protected.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    let _ = prune_and_mark(&dir, &protected, keep_recent);
}

fn prune_and_mark(dir: &Path, protected: &HashSet<String>, keep_recent: usize) -> Result<()> {
    prune_old_versions_in(
        &dir.join("versions"),
        protected,
        keep_recent,
        SystemTime::now(),
    )?;
    mark_pruned(dir);
    Ok(())
}

/// True when the last completed pass is older than the interval. The marker
/// is only written after a pass finishes (see [`mark_pruned`]), so a process
/// killed mid-walk (for example by an exec reload) does not suppress the next
/// attempt for a whole day.
fn prune_due(dir: &Path) -> bool {
    let marker = dir.join(PRUNE_MARKER);
    match std::fs::metadata(&marker).and_then(|meta| meta.modified()) {
        Ok(modified) => SystemTime::now()
            .duration_since(modified)
            .map(|age| age.as_secs() >= PRUNE_INTERVAL_SECS)
            .unwrap_or(true),
        Err(_) => true,
    }
}

fn mark_pruned(dir: &Path) {
    let _ = std::fs::write(dir.join(PRUNE_MARKER), b"1");
}

/// Core of [`prune_old_versions`], parameterized for unit tests.
/// Callers using a live store must hold a store lock BEFORE constructing their
/// `protected` snapshot and through this call, as the production caller does.
pub fn prune_old_versions_in(
    versions_dir: &Path,
    protected: &HashSet<String>,
    keep_recent: usize,
    now: SystemTime,
) -> Result<VersionPruneReport> {
    let mut candidates: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(versions_dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(now);
        candidates.push((modified, name, entry.path()));
    }
    // Newest first.
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut report = VersionPruneReport::default();
    let mut recent_kept = 0usize;
    let mut deletion_error = None;
    for (modified, name, path) in candidates {
        let too_new = now
            .duration_since(modified)
            .map(|age| age < MIN_VERSION_AGE)
            .unwrap_or(true);
        if protected.contains(&name) || too_new {
            report.kept.push(name);
            continue;
        }
        if recent_kept < keep_recent {
            recent_kept += 1;
            report.kept.push(name);
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => report.removed.push(name),
            Err(error) => {
                report.kept.push(name);
                deletion_error = Some(error);
            }
        }
    }
    if let Some(error) = deletion_error {
        return Err(error.into());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};

    #[test]
    fn primary_manifest_damage_blocks_daily_prune_despite_a_valid_backup() {
        crate::tests::with_temp_jcode_home(|| {
            let manifest = crate::manifest_path().unwrap();
            fs::create_dir_all(manifest.parent().unwrap()).unwrap();
            fs::write(&manifest, "not json").unwrap();
            fs::write(manifest.with_extension("bak"), "{}").unwrap();
            assert!(BuildManifest::load().is_ok());
            assert_eq!(fs::read_to_string(&manifest).unwrap(), "not json");
            assert!(protected_versions().is_err());
        });
    }

    #[cfg(unix)]
    #[test]
    fn failed_deletion_does_not_skip_other_candidates() {
        use std::os::unix::fs::PermissionsExt;
        if std::process::Command::new("id")
            .arg("-u")
            .output()
            .unwrap()
            .stdout
            == b"0\n"
        {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        make_version(temp.path(), "blocked", DAY * 3);
        make_version(temp.path(), "deletable", DAY * 4);
        let blocked = temp.path().join("blocked");
        let locked = blocked.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("file"), b"fixture").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        File::open(&blocked)
            .unwrap()
            .set_modified(SystemTime::now() - DAY * 3)
            .unwrap();
        let result = prune_old_versions_in(temp.path(), &HashSet::new(), 0, SystemTime::now());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        assert!(blocked.exists());
        assert!(!temp.path().join("deletable").exists());
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn make_version(dir: &Path, name: &str, age: Duration) {
        let version = dir.join(name);
        fs::create_dir_all(&version).unwrap();
        fs::write(version.join("jcode"), b"bin").unwrap();
        File::open(&version)
            .and_then(|file| file.set_modified(SystemTime::now() - age))
            .unwrap();
    }

    #[test]
    fn keeps_protected_recent_and_fresh_versions() {
        let temp = tempfile::tempdir().unwrap();
        let versions = temp.path();
        // v0 is newest (installed an hour ago), v9 is oldest.
        make_version(versions, "v0", Duration::from_secs(3600));
        for i in 1..10u64 {
            make_version(versions, &format!("v{i}"), DAY * (i as u32 + 1));
        }
        let protected: HashSet<String> = ["v9".to_string()].into_iter().collect();

        let report = prune_old_versions_in(versions, &protected, 3, SystemTime::now()).unwrap();

        // v0 too fresh, v1-v3 recent, v9 protected.
        for kept in ["v0", "v1", "v2", "v3", "v9"] {
            assert!(versions.join(kept).exists(), "{kept} should be kept");
        }
        for removed in ["v4", "v5", "v6", "v7", "v8"] {
            assert!(!versions.join(removed).exists(), "{removed} should go");
        }
        assert_eq!(report.removed.len(), 5);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn idle_prune_skips_contended_store_without_deletion_or_completion_marker() {
        crate::tests::with_temp_jcode_home(|| {
            let builds = builds_dir().unwrap();
            let versions = builds.join("versions");
            make_version(&versions, "oldest", DAY * 5);
            make_version(&versions, "newer", DAY * 3);
            let previous_keep = jcode_env::var_os(KEEP_VERSIONS_ENV);
            jcode_core::env::set_var(KEEP_VERSIONS_ENV, "1");

            // Take the actual kernel lock on an independent open file, not a
            // reentrant guard. Keep it held until the idle call has returned.
            let lock = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(builds.join(".store.lock"))
                .unwrap();
            lock.try_lock().unwrap();
            let (finished, receive) = std::sync::mpsc::sync_channel(1);
            let worker = std::thread::spawn(move || {
                prune_old_versions();
                finished.send(()).unwrap();
            });
            let returned_while_locked = receive.recv_timeout(Duration::from_secs(2));
            // Release even if the old blocking implementation regresses, so
            // failure is bounded rather than leaving a worker parked for 30s.
            drop(lock);
            let joined = worker.join();
            if let Some(previous_keep) = previous_keep {
                jcode_core::env::set_var(KEEP_VERSIONS_ENV, previous_keep);
            } else {
                jcode_core::env::remove_var(KEEP_VERSIONS_ENV);
            }
            joined.unwrap();
            assert!(
                returned_while_locked.is_ok(),
                "idle pruning waited for the publisher"
            );
            assert!(versions.join("oldest").is_dir());
            assert!(!builds.join(PRUNE_MARKER).exists());
        });
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn idle_prune_keeps_ghe_backup_targets() {
        crate::tests::with_temp_jcode_home(|| {
            let builds = builds_dir().unwrap();
            let versions = builds.join("versions");
            make_version(&versions, "rollback", DAY * 10);
            make_version(&versions, "unreferenced", DAY * 9);
            for index in 0..10 {
                make_version(&versions, &format!("recent-{index}"), DAY * 2);
            }
            let backup = builds.join("ghe-install-backups/fixture");
            fs::create_dir_all(&backup).unwrap();
            fs::write(
                backup.join("target-0"),
                versions.join("rollback/jcode").to_str().unwrap(),
            )
            .unwrap();
            let previous_keep = jcode_env::var_os(KEEP_VERSIONS_ENV);
            jcode_core::env::set_var(KEEP_VERSIONS_ENV, "1");
            prune_old_versions();
            if let Some(previous_keep) = previous_keep {
                jcode_core::env::set_var(KEEP_VERSIONS_ENV, previous_keep);
            } else {
                jcode_core::env::remove_var(KEEP_VERSIONS_ENV);
            }
            assert!(versions.join("rollback/jcode").is_file());
            if builds.join(PRUNE_MARKER).is_file() {
                assert!(!versions.join("unreferenced").exists());
            } else {
                // Unknown live executables defer the entire pass, including
                // its completion marker; known-snapshot deletion is tested above.
                assert!(builds.join(".store.lock").exists());
                assert!(versions.join("unreferenced/jcode").is_file());
                for index in 0..10 {
                    assert!(versions.join(format!("recent-{index}/jcode")).is_file());
                }
            }
        });
    }

    #[test]
    fn failed_daily_pass_does_not_stamp_success() {
        let temp = tempfile::tempdir().unwrap();
        assert!(prune_and_mark(temp.path(), &HashSet::new(), 0).is_err());
        assert!(!temp.path().join(PRUNE_MARKER).exists());
        assert!(prune_due(temp.path()));
        fs::create_dir(temp.path().join("versions")).unwrap();
        prune_and_mark(temp.path(), &HashSet::new(), 0).unwrap();
        assert!(!prune_due(temp.path()));
    }

    #[test]
    fn parses_version_from_binary_path() {
        assert_eq!(
            version_from_binary_path(Path::new("/h/.jcode/builds/versions/abc123/jcode")),
            Some("abc123".to_string())
        );
        assert_eq!(
            version_from_binary_path(Path::new("/h/target/selfdev/jcode")),
            None
        );
    }
}
