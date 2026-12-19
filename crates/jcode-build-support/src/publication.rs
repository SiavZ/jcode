// Purpose: Stage flat release payloads and publish channels and the launcher in a locked transaction.
// Invariants: Hash the staged local copy and reuse an existing version only after checking every file and byte.
// Outbound module/file tree:
// crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/platform_support.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tempfile [runtime]
// Inbound consuming file tree:
// crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/publication/tests/processes.rs
// └── crates/jcode-build-support/src/tests/activation.rs
//! Installer publication as one kernel-locked transaction.

use crate::{acquire_build_store_lock, binary_name, builds_dir};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Both install paths publish stable and current. The channel selects the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedBuildChannel {
    Stable,
    Current,
}

/// Publish a prepared flat payload directory, its channels, markers and launcher.
///
/// Run this with the newly built/downloaded binary outside the version store.
/// Old binaries without this helper must fail closed, not fall back to unlocked
/// shell publication. No external locking executable or library is required.
pub fn publish_prepared_build(
    source_dir: &Path,
    version: &str,
    channel: PreparedBuildChannel,
    launcher: &Path,
    termux_launcher: bool,
) -> Result<PathBuf> {
    if termux_launcher && cfg!(windows) {
        anyhow::bail!("Termux launchers are not supported on Windows");
    }
    let _store_lock = acquire_build_store_lock()?;
    let binary = install_prepared_payload(source_dir, version)?;
    #[cfg(all(test, unix))]
    publication_barrier()?;
    let previous_shared = crate::read_shared_server_version()?;
    let previous_stable = crate::read_stable_version()?;
    if !crate::shared_server_binary_path()?.exists()
        || previous_shared.as_deref().is_some_and(|shared| {
            !shared.trim().is_empty()
                && (previous_stable.as_deref().map(str::trim) == Some(shared.trim())
                    || crate::is_release_channel_marker(shared))
        })
    {
        crate::update_shared_server_symlink(version)?;
    }
    crate::update_stable_symlink(version)?;
    crate::update_current_symlink(version)?;
    let channel_binary = match channel {
        PreparedBuildChannel::Stable => crate::stable_binary_path()?,
        PreparedBuildChannel::Current => crate::current_binary_path()?,
    };
    if let Some(parent) = launcher.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = launcher.with_file_name(format!(".jcode-publish-{}", std::process::id()));
    if termux_launcher {
        let quoted = channel_binary.to_string_lossy().replace('\'', "'\\''");
        std::fs::write(
            &temporary,
            format!("#!/usr/bin/env bash\nunset LD_PRELOAD\nexec '{quoted}' \"$@\"\n"),
        )?;
        crate::platform_support::set_permissions_executable(&temporary)?;
        std::fs::rename(&temporary, launcher)?;
    } else {
        crate::platform_support::atomic_symlink_swap(&channel_binary, launcher, &temporary)?;
    }
    Ok(binary)
}

/// Install a flat release payload. Keep an outer store lock through channel publication.
pub fn install_prepared_payload(source_dir: &Path, version: &str) -> Result<PathBuf> {
    validate_version(version)?;
    let _store_lock = acquire_build_store_lock()?;
    // Validate the entire payload before mutating the store. Archives must be
    // unpacked into a dedicated directory, not the download/build scratch root.
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(source_dir).context("Reading prepared build payload")? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            anyhow::bail!(
                "Prepared build payload must contain only regular files: {}",
                entry.path().display()
            );
        }
        sources.push((entry.file_name(), entry.path()));
    }
    if !sources.iter().any(|(name, _)| name == binary_name()) {
        anyhow::bail!("Prepared build payload is missing {}", binary_name());
    }
    let versions = builds_dir()?.join("versions");
    std::fs::create_dir_all(&versions)?;
    let canonical_versions = std::fs::canonicalize(&versions)?;
    let source_dir = std::fs::canonicalize(source_dir)?;
    if source_dir.starts_with(&canonical_versions) {
        anyhow::bail!("Prepared build source must be outside the immutable version store");
    }
    install_files(&versions, version, sources)
}

pub(super) fn install_files(
    versions: &Path,
    version: &str,
    sources: Vec<(std::ffi::OsString, PathBuf)>,
) -> Result<PathBuf> {
    if !reuse_existing(versions, version, &sources)? {
        let staged = stage_files(versions, sources)?;
        std::fs::rename(staged.path(), versions.join(version))?;
    }
    Ok(versions.join(version).join(binary_name()))
}

pub fn local_binary_version(binary: &Path, source_label: &str) -> Result<String> {
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    std::io::copy(&mut std::fs::File::open(binary)?, &mut digest)?;
    Ok(format!("{source_label}-{:x}", digest.finalize()))
}

/// Local profiles and toolchains can produce different bytes from the same checkout.
/// Hold the outer store lock through publication of all references.
pub fn install_local_binary(source: &Path, source_label: &str) -> Result<(String, PathBuf)> {
    validate_version(source_label)?;
    anyhow::ensure!(source.is_file(), "Binary not found at {:?}", source);
    let _store_lock = acquire_build_store_lock()?;
    let versions = builds_dir()?.join("versions");
    std::fs::create_dir_all(&versions)?;
    let staged = stage_files(&versions, vec![(binary_name().into(), source.to_owned())])?;
    // Hash the staged copy: another build can replace the target while we publish.
    let binary = staged.path().join(binary_name());
    let version = local_binary_version(&binary, source_label)?;
    let destination = versions.join(&version);
    if !reuse_existing(&versions, &version, &[(binary_name().into(), binary)])? {
        std::fs::rename(staged.path(), &destination)?;
    }
    Ok((version, destination.join(binary_name())))
}

fn reuse_existing(
    versions: &Path,
    version: &str,
    sources: &[(std::ffi::OsString, PathBuf)],
) -> Result<bool> {
    let destination = versions.join(version);
    match std::fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if !metadata.file_type().is_dir() {
                anyhow::bail!("Installed version destination must be a real directory");
            }
            // Idempotent reinstallation is allowed only for an identical flat
            // payload. Never overwrite a published or mapped immutable binary.
            let entries: Vec<_> =
                std::fs::read_dir(&destination)?.collect::<std::io::Result<_>>()?;
            if entries.len() != sources.len() {
                anyhow::bail!(
                    "Installed version {version} already exists with a different payload"
                );
            }
            for (name, source) in sources {
                let target = destination.join(name);
                if !std::fs::symlink_metadata(&target)?.file_type().is_file()
                    || !same_file_contents(source, &target)?
                {
                    anyhow::bail!(
                        "Installed version {version} already exists with a different payload"
                    );
                }
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn stage_files(
    versions: &Path,
    sources: Vec<(std::ffi::OsString, PathBuf)>,
) -> Result<tempfile::TempDir> {
    let staged = tempfile::Builder::new()
        .prefix(".publish-")
        .tempdir_in(versions)?;
    // The release wrapper and payload must have the same freshness.
    let stamp = std::time::SystemTime::now();
    for (name, source) in sources {
        let target = staged.path().join(name);
        std::fs::copy(source, &target)?;
        std::fs::File::options()
            .read(true)
            .write(cfg!(windows))
            .open(&target)
            .and_then(|file| file.set_modified(stamp))
            .with_context(|| format!("Setting payload timestamp for {}", target.display()))?;
        if target.file_name().is_some_and(|name| name == binary_name())
            || target
                .extension()
                .is_some_and(|extension| extension == "bin")
        {
            crate::platform_support::set_permissions_executable(&target)?;
        }
    }
    Ok(staged)
}

pub(crate) fn same_file_contents(left: &Path, right: &Path) -> Result<bool> {
    use std::io::{BufReader, Read};
    if std::fs::metadata(left)?.len() != std::fs::metadata(right)?.len() {
        return Ok(false);
    }
    let mut left = BufReader::new(std::fs::File::open(left)?);
    let mut right = BufReader::new(std::fs::File::open(right)?);
    let mut left_bytes = [0; 16 * 1024];
    let mut right_bytes = [0; 16 * 1024];
    loop {
        let count = left.read(&mut left_bytes)?;
        if count == 0 {
            return Ok(true);
        }
        right.read_exact(&mut right_bytes[..count])?;
        if left_bytes[..count] != right_bytes[..count] {
            return Ok(false);
        }
    }
}

pub(crate) fn validate_version(version: &str) -> Result<()> {
    if version.is_empty()
        || version.trim() != version
        || version.starts_with('.')
        || version.contains(['/', '\\', ':'])
        || version.chars().any(char::is_control)
    {
        anyhow::bail!("Invalid installed version label: {version:?}");
    }
    Ok(())
}

#[cfg(all(test, unix))]
fn publication_barrier() -> Result<()> {
    use std::io::Write;
    if let Some(socket) = jcode_env::var_os("JCODE_TEST_PUBLICATION_SOCKET") {
        let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
        stream.write_all(b"copied")?;
        let mut release = [0];
        read_exact_bounded(&mut stream, &mut release)?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
fn read_exact_bounded(
    stream: &mut std::os::unix::net::UnixStream,
    bytes: &mut [u8],
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Read};
    use std::time::{Duration, Instant};
    // Some macOS AF_UNIX implementations reject SO_RCVTIMEO. Use explicit
    // nonblocking reads with a wall-clock deadline instead of socket timeouts.
    stream.set_nonblocking(true)?;
    let started = Instant::now();
    let mut offset = 0;
    while offset < bytes.len() {
        match stream.read(&mut bytes[offset..]) {
            Ok(0) => return Err(Error::from(ErrorKind::UnexpectedEof)),
            Ok(count) => offset += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if started.elapsed() >= Duration::from_secs(15) {
                    return Err(Error::new(
                        ErrorKind::TimedOut,
                        "publication barrier timed out",
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
