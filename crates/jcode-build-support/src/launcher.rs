// Purpose: Resolve the user launcher and select client, shared server and reload binaries.
// Invariants: Honor install overrides, prefer current for clients and compare executable payload timestamps for reload.
// Outbound module/file tree:
// crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/platform_support.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/tests/reload.rs
// ├── crates/jcode-companion/src/jarvis_launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
use super::paths::{binary_mtime, newest_existing_binary};
use super::{
    binary_name, binary_stem, canary_binary_path, current_binary_path, find_dev_binary,
    get_repo_dir, read_current_version, read_shared_server_version, read_stable_version,
    release_binary_path, resolve_binary_payload, selfdev_binary_path, shared_server_binary_path,
    stable_binary_path,
};
use anyhow::Result;
use jcode_storage as storage;
use std::path::{Path, PathBuf};

fn existing_binary(path: Result<PathBuf>, label: &'static str) -> Option<(PathBuf, &'static str)> {
    match path {
        Ok(path) => path.exists().then_some((path, label)),
        Err(err) => {
            jcode_logging::warn(&format!("Cannot resolve {label} binary: {err}"));
            None
        }
    }
}

fn running_binary() -> Option<(PathBuf, &'static str)> {
    match std::env::current_exe() {
        Ok(exe) => Some((exe, "current")),
        Err(err) => {
            jcode_logging::warn(&format!("Cannot locate running executable: {err}"));
            None
        }
    }
}

fn home_dir() -> Result<PathBuf> {
    jcode_env::var("HOME")
        .map(PathBuf::from)
        .or_else(|_| jcode_env::var("USERPROFILE").map(PathBuf::from))
        .map_err(|_| anyhow::anyhow!("HOME/USERPROFILE not set"))
}

fn non_empty_env_path(name: &str) -> Option<PathBuf> {
    match jcode_env::var(name) {
        Ok(value) => {
            let path = value.trim();
            (!path.is_empty()).then(|| PathBuf::from(path))
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            jcode_logging::warn(&format!("Ignoring non-Unicode {name}"));
            None
        }
    }
}

/// Directory for the single launcher path users execute from PATH.
///
/// Defaults to `~/.local/bin` on Unix, `%LOCALAPPDATA%\jcode\bin` on Windows.
/// Overridable with `JCODE_INSTALL_DIR`.
pub fn launcher_dir() -> Result<PathBuf> {
    if let Some(custom) = non_empty_env_path("JCODE_INSTALL_DIR") {
        return Ok(custom);
    }

    if let Some(sandbox_home) = non_empty_env_path("JCODE_HOME") {
        return Ok(sandbox_home.join("bin"));
    }

    #[cfg(windows)]
    {
        if let Ok(local) = jcode_env::var("LOCALAPPDATA") {
            return Ok(PathBuf::from(local).join("jcode").join("bin"));
        }
        Ok(home_dir()?
            .join("AppData")
            .join("Local")
            .join("jcode")
            .join("bin"))
    }
    #[cfg(not(windows))]
    {
        Ok(home_dir()?.join(".local").join("bin"))
    }
}

/// Path to the launcher binary (`~/.local/bin/jcode` by default).
pub fn launcher_binary_path() -> Result<PathBuf> {
    Ok(launcher_dir()?.join(binary_name()))
}

fn update_launcher_symlink(target: &Path) -> Result<PathBuf> {
    let _store_lock = crate::acquire_build_store_lock()?;
    let launcher = launcher_binary_path()?;

    if let Some(parent) = launcher.parent() {
        storage::ensure_dir(parent)?;
    }

    let temp = launcher
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            ".{}-launcher-{}",
            binary_stem(),
            std::process::id()
        ));

    crate::platform_support::atomic_symlink_swap(target, &launcher, &temp)?;
    Ok(launcher)
}

/// Update launcher path to point at the current channel binary.
pub fn update_launcher_symlink_to_current() -> Result<PathBuf> {
    let current = current_binary_path()?;
    update_launcher_symlink(&current)
}

/// Update launcher path to point at the stable channel binary.
pub fn update_launcher_symlink_to_stable() -> Result<PathBuf> {
    let stable = stable_binary_path()?;
    update_launcher_symlink(&stable)
}

/// Resolve which client binary should be considered for launches, updates, and reloads.
///
/// Order matters:
/// - Prefer the published `current` channel first (active local build)
/// - Self-dev sessions can fall back to an unpublished repo build from `target/selfdev` or `target/release`
/// - Then the self-dev canary channel
/// - Then launcher path
/// - Then stable channel path
/// - Finally currently running executable
pub fn client_update_candidate(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    if let Some(current) = existing_binary(current_binary_path(), "current") {
        return Some(current);
    }

    if is_selfdev_session {
        if let Some(repo_dir) = get_repo_dir()
            && let Some(dev) = find_dev_binary(&repo_dir)
            && dev.exists()
        {
            return Some((dev, "dev"));
        }
        if let Some(canary) = existing_binary(canary_binary_path(), "canary") {
            return Some(canary);
        }
    }

    if let Some(launcher) = existing_binary(launcher_binary_path(), "launcher") {
        return Some(launcher);
    }

    if let Some(stable) = existing_binary(stable_binary_path(), "stable") {
        return Some(stable);
    }

    running_binary()
}

/// Resolve the binary that the shared daemon should spawn or reload into.
///
/// This intentionally does not follow the fast-moving `current` channel. The
/// shared server should only run binaries that were explicitly promoted onto the
/// shared-server channel (or stable as fallback), so local dirty self-dev builds
/// stop taking out every client by accident.
pub fn shared_server_update_candidate(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    let shared_server = existing_binary(shared_server_binary_path(), "shared-server");
    if is_selfdev_session {
        if let Some(shared_server) = shared_server {
            return Some(shared_server);
        }
    } else if let Some(shared_server) = shared_server
        && shared_server_channel_is_current_enough()
    {
        return Some(shared_server);
    }

    if let Some(stable) = existing_binary(stable_binary_path(), "stable") {
        return Some(stable);
    }

    running_binary()
}

fn channel_marker(channel: &str, marker: Result<Option<String>>) -> Option<String> {
    marker.unwrap_or_else(|err| {
        jcode_logging::warn(&format!("Cannot read {channel} version marker: {err}"));
        None
    })
}

fn shared_server_channel_is_current_enough() -> bool {
    let Some(shared) = channel_marker("shared-server", read_shared_server_version()) else {
        return false;
    };
    channel_marker("stable", read_stable_version()).as_ref() == Some(&shared)
        || channel_marker("current", read_current_version()).as_ref() == Some(&shared)
}

fn normalize_version_marker(value: &str) -> String {
    let value = value.trim();
    let value = value.strip_prefix('v').unwrap_or(value);
    value
        .split([' ', '(', ')'])
        .next()
        .unwrap_or(value)
        .trim()
        .to_string()
}

pub fn version_matches_installed_channel(version: &str, git_hash: &str) -> bool {
    let version = normalize_version_marker(version);
    let git_hash = git_hash.trim();
    let mut saw_marker = false;
    for marker in [
        channel_marker("stable", read_stable_version()),
        channel_marker("current", read_current_version()),
    ]
    .into_iter()
    .flatten()
    {
        saw_marker = true;
        if normalize_version_marker(&marker) == version {
            return true;
        }
        if !git_hash.is_empty()
            && git_hash != "unknown"
            && (marker == git_hash || marker.starts_with(git_hash))
        {
            return true;
        }
    }
    !saw_marker
}

/// Resolve the best binary to use for `/reload`.
///
/// This mostly follows `client_update_candidate`, but if a freshly built repo
/// release binary exists and is newer than the selected channel binary, prefer
/// that so local rebuilds can reload correctly even if publishing the build
/// failed.
pub fn preferred_reload_candidate(is_selfdev_session: bool) -> Option<(PathBuf, &'static str)> {
    let candidate = client_update_candidate(is_selfdev_session);

    let repo_binary = get_repo_dir().and_then(|repo_dir| {
        if is_selfdev_session {
            newest_existing_binary(vec![
                (selfdev_binary_path(&repo_dir), "repo-selfdev"),
                (release_binary_path(&repo_dir), "repo-release"),
            ])
        } else {
            newest_existing_binary(vec![(release_binary_path(&repo_dir), "repo-release")])
        }
    });

    let repo_is_newer = |repo: &Path, current: &Path| {
        // `current` may be a channel symlink to a release wrapper script;
        // compare the payload that actually runs, not the wrapper.
        match (
            binary_mtime(repo),
            binary_mtime(&resolve_binary_payload(current)),
        ) {
            (Some(repo), Some(current)) => repo > current,
            (Some(_), None) => true,
            _ => false,
        }
    };

    match (repo_binary, candidate) {
        (Some((repo, label)), Some((current, _))) if repo_is_newer(&repo, &current) => {
            Some((repo, label))
        }
        (Some((repo, label)), None) => Some((repo, label)),
        (_, Some(candidate)) => Some(candidate),
        (None, None) => None,
    }
}
