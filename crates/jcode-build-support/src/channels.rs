// Purpose: Advance installed build links and version markers and repair stale shared servers.
// Invariants: Lock channel changes, publish links before markers and preserve deliberate local pins during repair.
// Outbound module/file tree:
// crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/platform_support.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// └── crates/jcode-build-support/src/tests/reload.rs
use crate::{
    acquire_build_store_lock, binary_name, binary_stem, builds_dir, current_version_file,
    read_shared_server_version, read_stable_version, resolve_binary_payload,
    shared_server_binary_path, shared_server_version_file, stable_binary_path, stable_version_file,
    version_binary_path,
};
use anyhow::Result;
use jcode_storage as storage;
use std::path::PathBuf;

fn update_channel_symlink(channel: &str, version: &str) -> Result<PathBuf> {
    let channel_dir = builds_dir()?.join(channel);
    storage::ensure_dir(&channel_dir)?;

    let link_path = channel_dir.join(binary_name());
    let target = version_binary_path(version)?;
    if !target.exists() {
        anyhow::bail!("Version binary not found at {:?}", target);
    }

    let temp = channel_dir.join(format!(
        ".{}-{}-{}",
        binary_stem(),
        channel,
        std::process::id()
    ));
    crate::platform_support::atomic_symlink_swap(&target, &link_path, &temp)?;

    Ok(link_path)
}

/// Update stable symlink to point to a version and publish stable-version marker.
pub fn update_stable_symlink(version: &str) -> Result<PathBuf> {
    let _store_lock = acquire_build_store_lock()?;
    let stable_link = update_channel_symlink("stable", version)?;
    std::fs::write(stable_version_file()?, version)?;
    Ok(stable_link)
}

/// Update current symlink to point to a version and publish current-version marker.
pub fn update_current_symlink(version: &str) -> Result<PathBuf> {
    let _store_lock = acquire_build_store_lock()?;
    let current_link = update_channel_symlink("current", version)?;
    std::fs::write(current_version_file()?, version)?;
    Ok(current_link)
}

/// Update the shared server symlink to point to a version and publish the
/// shared-server-version marker.
pub fn update_shared_server_symlink(version: &str) -> Result<PathBuf> {
    let _store_lock = acquire_build_store_lock()?;
    let shared_link = update_channel_symlink("shared-server", version)?;
    std::fs::write(shared_server_version_file()?, version)?;
    Ok(shared_link)
}

/// Promote an already installed immutable version onto the shared server channel.
pub fn promote_version_to_shared_server(version: &str) -> Result<Option<String>> {
    let _store_lock = acquire_build_store_lock()?;
    if version.is_empty()
        || version.trim() != version
        || version == "."
        || version == ".."
        || version.contains(['/', '\\', ':'])
    {
        anyhow::bail!("Invalid installed version label: {version:?}");
    }
    let previous = read_shared_server_version()?;
    if previous.as_deref() == Some(version) {
        let target = version_binary_path(version)?;
        if !target.exists() {
            anyhow::bail!("Version binary not found at {:?}", target);
        }
        return Ok(previous);
    }
    update_shared_server_symlink(version)?;
    Ok(previous)
}

/// Returns true when the `shared-server` channel is merely tracking the
/// `stable` channel rather than pinned to a deliberately-promoted build (e.g. a
/// local self-dev binary).
///
/// Updates only advance `current`/`stable`, so the long-lived daemon's reload
/// target (`shared-server`) can drift behind an update. When the channel was
/// just following stable we want updates to carry it forward automatically;
/// when it was explicitly promoted to a self-dev build we must leave it alone
/// so an update never silently wipes that build out from under a force reload.
///
/// A never-promoted (missing/empty) shared-server marker counts as "tracking":
/// there is no deliberate build to protect, so it is safe for updates to begin
/// populating the channel.
pub fn shared_server_tracks_stable() -> Result<bool> {
    let shared = read_shared_server_version()?;
    let shared = shared.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let Some(shared) = shared else {
        return Ok(true);
    };
    let stable = read_stable_version()?;
    let stable = stable.as_deref().map(str::trim).filter(|s| !s.is_empty());
    Ok(stable == Some(shared))
}

/// Advance the `shared-server` channel to `version`, but only when it is
/// currently tracking `stable` (see [`shared_server_tracks_stable`]). Returns
/// `Ok(true)` when the channel was advanced.
///
/// Callers in the update path MUST invoke this *before* moving the `stable`
/// marker, otherwise the pre-update comparison would always disagree.
pub fn advance_shared_server_if_tracking_stable(version: &str) -> Result<bool> {
    let _store_lock = acquire_build_store_lock()?;
    if shared_server_tracks_stable()? {
        update_shared_server_symlink(version)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Outcome of [`repair_stale_shared_server_channel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedServerRepair {
    /// The `shared-server` channel was repointed at the installed `stable`
    /// release because stable was strictly newer on disk.
    Repaired {
        previous: Option<String>,
        repaired_to: String,
    },
    /// Nothing to do: shared-server is already at/newer than stable, or there is
    /// no usable stable target.
    AlreadyCurrent,
}

/// Drag a *stale* `shared-server` channel forward to the installed `stable`
/// release so a long-lived daemon can actually reload into a newer binary.
///
/// This is the client-side counterpart to [`advance_shared_server_if_tracking_stable`].
/// Updates advance `stable` but only advance `shared-server` *during the install
/// path*; a client that is already on the newest release (so `/update` is a
/// no-op) never re-runs that install path, leaving a long-lived older daemon
/// pinned to its old `shared-server` binary forever. A newer client that detects
/// an older server calls this to repoint `shared-server` -> `stable` before
/// asking the server to reload, so the forced reload has a strictly-newer target
/// to exec into instead of re-execing the same old binary (the "current client,
/// stale server" report).
///
/// Safety: we only repair when the `stable` binary is *strictly newer by mtime*
/// than the current `shared-server` binary. That preserves a deliberately-pinned
/// self-dev `shared-server` build whenever it is at least as fresh as stable (the
/// case the pin exists to protect), and never downgrades the channel.
pub fn repair_stale_shared_server_channel() -> Result<SharedServerRepair> {
    let _store_lock = acquire_build_store_lock()?;
    let stable_version = read_stable_version()?;
    let Some(stable_version) = stable_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(SharedServerRepair::AlreadyCurrent);
    };

    let stable_binary = stable_binary_path()?;
    if !stable_binary.exists() {
        return Ok(SharedServerRepair::AlreadyCurrent);
    }

    // If shared-server already resolves to the same version marker, there is
    // nothing to repair.
    let previous = read_shared_server_version()?;
    if previous.as_deref().map(str::trim).filter(|s| !s.is_empty()) == Some(stable_version) {
        return Ok(SharedServerRepair::AlreadyCurrent);
    }
    if previous
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|previous| !is_release_channel_marker(previous))
    {
        return Ok(SharedServerRepair::AlreadyCurrent);
    }

    // Only repair when stable is strictly newer than the current shared-server
    // binary on disk. This never downgrades, and it preserves a self-dev pin
    // that is fresher than stable.
    let shared_binary = shared_server_binary_path()?;
    if !shared_server_binary_is_strictly_older_than(&shared_binary, &stable_binary) {
        return Ok(SharedServerRepair::AlreadyCurrent);
    }

    update_shared_server_symlink(stable_version)?;
    Ok(SharedServerRepair::Repaired {
        previous: previous
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        repaired_to: stable_version.to_string(),
    })
}

pub(super) fn is_release_channel_marker(marker: &str) -> bool {
    let marker = marker.trim();
    let marker = marker.strip_prefix('v').unwrap_or(marker);
    if marker.starts_with("main-") {
        return true;
    }
    if let Some(rest) = marker.strip_prefix("selfdev-")
        && let Some((platform, sha)) = rest.split_once('-')
    {
        return !platform.is_empty()
            && platform
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && sha.len() == 40
            && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    }
    let core = marker
        .split_once(['-', '+'])
        .map_or(marker, |(base, _)| base);
    let mut parts = core.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && [major, minor, patch]
            .into_iter()
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

/// True when `shared` exists and is strictly older (by mtime) than `stable`, or
/// when `shared` is missing entirely (nothing to protect). Any mtime
/// uncertainty on an existing shared binary is treated as "not older" so we
/// never repair away an unverifiable (possibly newer) pinned build.
///
/// Both paths are resolved through [`resolve_binary_payload`] so release
/// installs (wrapper script + `.bin` payload) compare the payloads that
/// actually run instead of the tiny wrapper scripts, whose mtimes carry no
/// version information.
fn shared_server_binary_is_strictly_older_than(
    shared: &std::path::Path,
    stable: &std::path::Path,
) -> bool {
    let mtime = |path: &std::path::Path| crate::paths::binary_mtime(&resolve_binary_payload(path));
    let stable_mtime = match mtime(stable) {
        Some(m) => m,
        None => return false,
    };
    if !shared.exists() {
        // No deliberate pin on disk; safe to point the channel at stable.
        return true;
    }
    match mtime(shared) {
        Some(shared_mtime) => shared_mtime < stable_mtime,
        None => false,
    }
}

/// Update canary symlink to point to a version
pub fn update_canary_symlink(hash: &str) -> Result<()> {
    let _store_lock = acquire_build_store_lock()?;
    update_channel_symlink("canary", hash)?;
    Ok(())
}
