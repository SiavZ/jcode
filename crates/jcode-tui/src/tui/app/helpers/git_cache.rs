// Purpose: Serve cached branch and change data while scheduling probes on expiry or worktree activity.
// Invariants: Guard refreshes with the cache lock, periodically recheck unchanged stamps and bound first-frame waiting.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_watch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget.rs
use super::*;
use crate::tui::info_widget::GitInfo;
use std::sync::Mutex;
use std::time::Duration;
/// Stale-while-revalidate cache for the git status widget. Module-level so the
/// app can force a refresh the moment it mutates the repo (commit, shell, file
/// edits) instead of waiting out the TTL with a stale branch/dirty count.
type GitInfoCacheEntry = (std::time::Instant, Option<GitInfo>, bool);
static GIT_INFO_CACHE: Mutex<Option<GitInfoCacheEntry>> = Mutex::new(None);
/// Cheap `.git` metadata stamp from the last full probe, plus when that probe
/// ran. While the stamp is unchanged, TTL expiry only re-stats a few files
/// instead of spawning six git processes every 5s per client.
static GIT_PROBE_STAMP: Mutex<Option<(std::time::Instant, GitStamp)>> = Mutex::new(None);

/// Full probes still run this often with an unchanged stamp, because editor
/// writes to tracked files do not touch `.git` until something stages them.
#[cfg(not(test))]
const GIT_FULL_PROBE_INTERVAL: Duration = Duration::from_secs(60);

type GitStamp = Vec<(std::path::PathBuf, Option<(std::time::SystemTime, u64)>)>;

/// mtimes of the files that change on commit, checkout, stage, fetch, and
/// branch updates. `None` when the git dir cannot be resolved cheaply.
fn git_stamp(repo_root: &std::path::Path) -> Option<GitStamp> {
    let git_dir = repo_root.join(".git");
    if !git_dir.is_dir() {
        return None;
    }
    let mut paths = vec![
        git_dir.join("HEAD"),
        git_dir.join("index"),
        git_dir.join("FETCH_HEAD"),
        git_dir.join("packed-refs"),
    ];
    if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD"))
        && let Some(reference) = head.trim().strip_prefix("ref: ")
    {
        paths.push(git_dir.join(reference));
        if let Some(branch) = reference.strip_prefix("refs/heads/") {
            paths.push(git_dir.join("refs/remotes/origin").join(branch));
        }
    }
    Some(
        paths
            .into_iter()
            .map(|path| {
                let meta = match std::fs::metadata(&path).and_then(|m| Ok((m.modified()?, m.len())))
                {
                    Ok(meta) => Some(meta),
                    Err(error) => {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            crate::logging::debug(&format!(
                                "Git metadata probe failed for {}: {error}",
                                path.display()
                            ));
                        }
                        None
                    }
                };
                (path, meta)
            })
            .collect(),
    )
}

/// Force the git-status widget cache to refetch on its next read.
///
/// Call this right after the app changes the working tree or HEAD (commits,
/// shell commands, file edits) so the info widget reflects the new repo state
/// immediately rather than after the 5s TTL. Stale-while-revalidate still
/// applies: the next read returns the last value and kicks a background refresh.
pub(crate) fn invalidate_git_info_cache() {
    crate::tui::cloud_git::refresh_soon();
    if let Ok(mut guard) = GIT_INFO_CACHE.lock()
        && let Some((ts, _cached, refreshing)) = guard.as_mut()
    {
        // Backdate the timestamp past the TTL so the next `gather_git_info`
        // treats the entry as expired and spawns a refresh, while still
        // returning the last-known value (no flicker to empty).
        *ts = backdated_now(Duration::from_secs(3600));
        *refreshing = false;
    }
    if let Ok(mut stamp) = GIT_PROBE_STAMP.lock() {
        *stamp = None;
    }
}

/// Pin the git-status widget to a fixed value for deterministic renders.
///
/// Full-frame artifact generators (onboarding screenshots) would otherwise
/// capture the live ahead/behind/dirty counts of whatever repo the generator
/// happens to run in. Marking the entry as `refreshing` keeps the TTL path
/// from spawning a background probe that overwrites the seed mid-render.
#[cfg(test)]
pub(crate) fn seed_git_info_cache_for_tests(info: Option<GitInfo>) {
    if let Ok(mut guard) = GIT_INFO_CACHE.lock() {
        *guard = Some((std::time::Instant::now(), info, true));
    }
}

#[cfg(test)]
pub(in crate::tui::app) fn gather_git_info() -> Option<GitInfo> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    GIT_INFO_CACHE
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().and_then(|(_, cached, _)| cached.clone()))
}

#[cfg(not(test))]
pub(in crate::tui::app) fn gather_git_info() -> Option<GitInfo> {
    if crate::tui::is_ssh_remote() {
        return None;
    }

    const TTL: Duration = Duration::from_secs(5);

    // Tests never probe the live repository. The probe runs on a background
    // thread and writes its answer into this process-global cache, so the
    // first test to call this gets `None` while every later test in the same
    // binary silently inherits the developer's real branch and dirty counts.
    // That made frame assertions depend on how many tests ran before them and
    // on whether the checkout happened to be clean.
    //
    // Tests that want git data seed it explicitly with
    // `seed_git_info_cache_for_tests`, which marks the entry `refreshing` and
    // is honored by the read below.
    #[cfg(test)]
    {
        return GIT_INFO_CACHE
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|(_, cached, _)| cached.clone()))
            .flatten();
    }

    #[cfg(not(test))]
    {
        if let Ok(mut guard) = GIT_INFO_CACHE.lock() {
            if let Some((ts, cached, refreshing)) = guard.as_mut() {
                if ts.elapsed() < TTL {
                    return cached.clone();
                }
                if *refreshing {
                    return cached.clone();
                }
                // The inotify watcher refreshes on change. Nothing to poll.
                if git_watch::is_healthy() {
                    *ts = std::time::Instant::now();
                    return cached.clone();
                }
                // Nothing in .git moved and the last full probe is recent:
                // extend the entry without spawning any git process.
                if let Some(root) = cached.as_ref().and_then(|info| info.repo_root.as_deref())
                    && let Ok(stamp_guard) = GIT_PROBE_STAMP.lock()
                    && let Some((probed_at, stamp)) = stamp_guard.as_ref()
                    && probed_at.elapsed() < GIT_FULL_PROBE_INTERVAL
                    && git_stamp(root).as_ref() == Some(stamp)
                {
                    *ts = std::time::Instant::now();
                    return cached.clone();
                }
                let stale = cached.clone();
                *refreshing = true;
                spawn_git_info_refresh();
                return stale;
            }

            *guard = Some((backdated_now(TTL + Duration::from_secs(1)), None, true));
            spawn_git_info_refresh();
        }
        None
    }
}

/// Run the git probe on a background thread and store the result. When the
/// value changed, wake the UI loop: the probe finishes between frames, and an
/// idle client otherwise kept showing the stale (or, at startup, empty) branch
/// and dirty counts until some unrelated event happened to redraw.
#[cfg(not(test))]
fn spawn_git_info_refresh() {
    std::thread::spawn(|| {
        run_git_info_refresh();
    });
}

/// Watcher callback: probe now, on the watcher thread (it is already
/// debounced and off the render path).
#[cfg(not(test))]
fn git_watch_changed() {
    if let Ok(mut guard) = GIT_INFO_CACHE.lock()
        && let Some((_, _, refreshing)) = guard.as_mut()
    {
        *refreshing = true;
    }
    run_git_info_refresh();
}

#[cfg(not(test))]
fn run_git_info_refresh() {
    {
        let result = gather_git_info_inner();
        if let Some(root) = result.as_ref().and_then(|info| info.repo_root.as_deref()) {
            git_watch::ensure_started(root, git_watch_changed);
        }
        if let Ok(mut stamp) = GIT_PROBE_STAMP.lock() {
            *stamp = result
                .as_ref()
                .and_then(|info| info.repo_root.as_deref())
                .and_then(git_stamp)
                .map(|s| (std::time::Instant::now(), s));
        }
        let changed = if let Ok(mut guard) = GIT_INFO_CACHE.lock() {
            let changed = guard
                .as_ref()
                .is_none_or(|(_, cached, _)| *cached != result);
            *guard = Some((std::time::Instant::now(), result, false));
            changed
        } else {
            false
        };
        if changed {
            crate::bus::Bus::global().publish(crate::bus::BusEvent::GitInfoRefreshed);
        }
    }
}

/// Start the git probe and give it up to `budget` to land before returning.
///
/// Called once just before the first frame. The probe usually finishes in a
/// couple of tens of milliseconds, so a short bounded wait lets the very first
/// frame already show the branch, dirty counts, and commits instead of
/// painting without them and growing a git section ~100ms later. If git is
/// slow (huge repo, cold cache, network filesystem) the wait times out and the
/// result arrives through the normal `GitInfoRefreshed` wake.
pub(crate) fn prime_git_info(budget: Duration) {
    #[cfg(not(test))]
    {
        if crate::tui::is_ssh_remote() {
            return;
        }
        let _ = gather_git_info();
        let deadline = std::time::Instant::now() + budget;
        loop {
            let pending = match GIT_INFO_CACHE.lock() {
                Ok(guard) => guard.as_ref().is_some_and(|(_, _, refreshing)| *refreshing),
                Err(error) => {
                    crate::logging::warn(&format!("Git warmup cache lock poisoned: {error}"));
                    false
                }
            };
            if !pending || std::time::Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[cfg(test)]
    let _ = budget;
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) fn gather_git_info_inner() -> Option<GitInfo> {
    gather_git_info_in(None)
}

#[cfg(test)]
mod git_stamp_tests {
    #[test]
    fn stamp_changes_when_head_ref_moves() {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().join(".git");
        std::fs::create_dir_all(git.join("refs/heads")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(git.join("refs/heads/main"), "a\n").unwrap();
        let before = super::git_stamp(dir.path()).unwrap();
        assert_eq!(super::git_stamp(dir.path()).unwrap(), before);
        std::fs::write(git.join("refs/heads/main"), "bb\n").unwrap();
        assert_ne!(super::git_stamp(dir.path()).unwrap(), before);
        assert!(super::git_stamp(&dir.path().join("missing")).is_none());
    }
}
