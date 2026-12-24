// Purpose: Check a source checkout for upstream commits, then pull, build and restart.
// Invariants: A pull is fast-forward only. Processes share one fetch per interval.
// Outbound module/file tree:
// src/cli/hot_exec/source_update.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/hot_exec.rs
use anyhow::Result;
use std::process::Command as ProcessCommand;

use super::reexec_command;
use crate::{build, update};

pub fn get_repo_dir() -> Option<std::path::PathBuf> {
    build::get_repo_dir()
}

/// Minimum interval between `git fetch` update probes across all jcode
/// processes. Every source-build client spawn used to fetch unconditionally,
/// so spawning N clients at once ran N concurrent `git fetch` + ssh sessions
/// against the remote. One probe per interval per machine is plenty; a marker
/// file's mtime coordinates it (same pattern as the session-backup pruner).
const UPDATE_FETCH_INTERVAL_SECS: u64 = 15 * 60;

pub(in crate::cli) fn claim_update_fetch_slot() -> bool {
    let Ok(base) = crate::storage::jcode_dir() else {
        // Cannot coordinate without a home dir; fall back to probing.
        return true;
    };
    let marker = base.join("update-fetch.stamp");
    if let Ok(metadata) = std::fs::metadata(&marker)
        && let Ok(modified) = metadata.modified()
        && let Ok(age) = std::time::SystemTime::now().duration_since(modified)
        && age.as_secs() < UPDATE_FETCH_INTERVAL_SECS
    {
        return false;
    }
    // Touch before fetching so a spawn burst collapses to ~one fetch.
    if let Err(error) = std::fs::write(&marker, b"1") {
        // Fetch anyway: skipping would report "up to date" from old refs forever.
        crate::logging::warn(&format!("Could not write {}: {error}", marker.display()));
    }
    true
}

/// `None` means the source checkout is unavailable or has no tracking branch.
pub fn check_for_updates() -> Result<Option<bool>> {
    check_for_updates_in(get_repo_dir().as_deref(), claim_update_fetch_slot)
}

pub(in crate::cli) fn check_for_updates_in(
    repo_dir: Option<&std::path::Path>,
    claim_fetch: impl FnOnce() -> bool,
) -> Result<Option<bool>> {
    let Some(repo_dir) = repo_dir else {
        return Ok(None);
    };
    // Unlike @{u}, these commands distinguish a valid local branch without
    // tracking from an inaccessible repository or a broken upstream ref.
    let branch = source_update_git(repo_dir, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
    if branch == "HEAD" {
        return Ok(None); // Detached source checkouts cannot be auto-updated either.
    }
    let upstream = source_update_git(repo_dir, &["for-each-ref", "--format=%(upstream)", &branch])?;
    if upstream.is_empty() {
        return Ok(None);
    }

    // Do not fetch or claim the shared throttle slot for an untracked branch.
    if claim_fetch() {
        source_update_git(repo_dir, &["fetch", "-q"])?;
    }
    // When another process claimed the slot, use the fresh-enough local refs.
    let behind = source_update_git(repo_dir, &["rev-list", "--count", "HEAD..@{u}"])?;
    let count: u64 = behind.parse()?;
    Ok(Some(count > 0))
}

fn source_update_git(repo_dir: &std::path::Path, args: &[&str]) -> Result<String> {
    use anyhow::Context;

    let output = ProcessCommand::new("git")
        .args(args)
        .current_dir(repo_dir)
        .output()
        .with_context(|| format!("Could not run git {}", args.join(" ")))?;
    if !output.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

/// True when the source checkout has local commits that upstream lacks, so a
/// fast-forward pull (and therefore auto-update) can never succeed. Returns
/// `None` when the repo or upstream cannot be inspected.
pub fn local_commits_ahead_of_upstream() -> Option<bool> {
    let repo_dir = get_repo_dir()?;
    let ahead = ProcessCommand::new("git")
        .args(["rev-list", "--count", "@{u}..HEAD"])
        .current_dir(&repo_dir)
        .output()
        .ok()?;
    if !ahead.status.success() {
        return None;
    }
    let count: u32 = String::from_utf8_lossy(&ahead.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    Some(count > 0)
}

pub fn run_auto_update() -> Result<()> {
    use crate::bus::{Bus, BusEvent, UpdateStatus};

    let repo_dir =
        get_repo_dir().ok_or_else(|| anyhow::anyhow!("Could not find jcode repository"))?;

    update::run_git_pull_ff_only(&repo_dir, true)?;

    crate::logging::info("Building updated source version...");
    let hash = build::current_git_hash(&repo_dir)?;
    let build_output = ProcessCommand::new("cargo")
        .args(["build", "--release"])
        .env("CARGO_TARGET_DIR", repo_dir.join("target"))
        .env("JCODE_BUILD_GIT_HASH", &hash)
        .current_dir(&repo_dir)
        .output()?;

    if !build_output.status.success() {
        let stderr = String::from_utf8_lossy(&build_output.stderr);
        let stdout = String::from_utf8_lossy(&build_output.stdout);
        if !stderr.trim().is_empty() {
            crate::logging::error(&format!("auto-update cargo stderr:\n{}", stderr.trim()));
        }
        if !stdout.trim().is_empty() {
            crate::logging::info(&format!("auto-update cargo stdout:\n{}", stdout.trim()));
        }
        anyhow::bail!("cargo build failed");
    }

    build::install_local_release(&repo_dir)?;

    let version = format!("main-{hash}");
    Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Installed {
        version: version.clone(),
    }));

    // With a live TUI session, let the app reload gracefully (input line
    // saved, current turn finished, session resumed) instead of exec-ing over
    // the running interface, which visibly resets the screen.
    if let Some(session_id) = crate::get_current_session() {
        use crate::bus::{ClientMaintenanceAction, SessionUpdateStatus};
        crate::logging::info(&format!(
            "Updated to {}. Requesting graceful session reload...",
            version
        ));
        Bus::global().publish(BusEvent::SessionUpdateStatus(
            SessionUpdateStatus::ReadyToReload {
                session_id,
                action: ClientMaintenanceAction::Update,
                version,
            },
        ));
        return Ok(());
    }

    crate::logging::info(&format!("Updated to {}. Restarting...", version));
    std::thread::sleep(std::time::Duration::from_millis(250));

    let exe = build::client_update_candidate(false)
        .map(|(p, _)| p)
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| anyhow::anyhow!("No executable path found after update"))?;
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| arg != "--serverless" && arg != "--no-serverless")
        .collect();

    // Before the user's arguments: after a `--` it would be read as one of them.
    let err = crate::platform::replace_process(reexec_command(&exe).arg("--no-update").args(&args));

    Err(anyhow::anyhow!(
        "Failed to exec new binary {:?}: {}",
        exe,
        err
    ))
}
