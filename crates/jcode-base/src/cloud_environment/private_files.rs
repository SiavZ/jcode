// Purpose: Resolve trusted roots and read, lock, publish or replace private workspace files.
// Invariants: Reject symlinks below the chosen root. Never overwrite an existing resource during publication and clean up staged files.
// Outbound module/file tree:
// crates/jcode-base/src/cloud_environment/private_files.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/cloud_environment/private_files.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// └── crates/jcode-base/src/cloud_environment/tests.rs
use anyhow::{Context, Result, bail, ensure};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Resolve the root's own location, which the user chose and which may pass
/// through symlinks (/var -> /private/var, a relocated ~/.jcode). Returns the
/// canonical existing prefix and the not-yet-created remainder of `base`.
fn resolve_root(base: &Path) -> Result<(PathBuf, PathBuf)> {
    ensure!(base.is_absolute(), "absolute root required");
    for existing in base.ancestors() {
        match existing.canonicalize() {
            Ok(real) => {
                let rest = base.strip_prefix(existing)?.to_path_buf();
                ensure!(
                    rest.components().all(|p| matches!(p, Component::Normal(_))),
                    "invalid root"
                );
                return Ok((real, rest));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    bail!("root unavailable")
}

/// Return the canonical path of `relative` under `base`, rejecting a symlink at
/// any component the store owns (below the root), including the leaf. The
/// root's own location is resolved, not rejected: only the store's contents can
/// be planted by someone else. Used before any reads and alongside O_NOFOLLOW
/// directory-descriptor operations for writes. A missing component is allowed.
pub fn checked_path(base: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|p| matches!(p, Component::Normal(_))),
        "invalid relative path"
    );
    let (mut path, rest) = resolve_root(base)?;
    for part in rest.components().chain(relative.components()) {
        path.push(part.as_os_str());
        match std::fs::symlink_metadata(&path) {
            Ok(m) => ensure!(!m.file_type().is_symlink(), "symlink denied"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

#[cfg(unix)]
fn open_parent(
    base: &Path,
    relative: &Path,
    create: bool,
) -> Result<(std::fs::File, std::ffi::CString)> {
    use std::os::unix::ffi::OsStrExt;
    // The resolved root has no symlinks, so the O_NOFOLLOW walk below fails
    // closed if any component is swapped for one after this check.
    let full = checked_path(base, relative)?;
    // Walk from / using anchored descriptors, so directory renames and symlink
    // substitution cannot redirect access outside the approved root.
    let mut dir = std::fs::File::open("/")?;
    let parent = full.parent().context("parent")?;
    for part in parent.components() {
        if let Component::Normal(p) = part {
            let name = std::ffi::CString::new(p.as_bytes())?;
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let mut opened = jcode_sys::openat(&dir, &name, flags, 0);
            if create
                && let Err(error) = &opened
                && error.kind() == std::io::ErrorKind::NotFound
            {
                if let Err(error) = jcode_sys::mkdirat(&dir, &name, 0o700)
                    && error.kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(error.into());
                }
                opened = jcode_sys::openat(&dir, &name, flags, 0);
            }
            dir = opened?;
        }
    }
    Ok((
        dir,
        std::ffi::CString::new(full.file_name().context("file")?.as_bytes())?,
    ))
}

pub fn read_private(base: &Path, relative: &Path) -> Result<Vec<u8>> {
    #[cfg(unix)]
    let file = {
        let (dir, name) = open_parent(base, relative, false)?;
        let file = jcode_sys::openat(
            &dir,
            &name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0,
        );
        ensure!(file.is_ok(), "resource unavailable");
        file?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(checked_path(base, relative)?)?;
    ensure!(file.metadata()?.is_file(), "regular file required");
    let mut bytes = Vec::new();
    file.take(MAX_PAYLOAD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_PAYLOAD_BYTES, "resource too large");
    Ok(bytes)
}

/// Publish atomically without overwriting any pre-existing object. Returns false
/// for differing existing data as well as identical data (both are safe skips).
pub fn publish_private(base: &Path, relative: &Path, bytes: &[u8]) -> Result<bool> {
    ensure!(bytes.len() <= MAX_PAYLOAD_BYTES, "resource too large");
    #[cfg(unix)]
    {
        let (dir, name) = open_parent(base, relative, true)?;
        let tmp = std::ffi::CString::new(format!(".jcode-env-{}", uuid::Uuid::new_v4()))?;
        let file = jcode_sys::openat(
            &dir,
            &tmp,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        );
        ensure!(file.is_ok(), "cannot stage resource");
        let mut file = file?;
        let result = (|| -> Result<bool> {
            file.write_all(bytes)?;
            file.sync_all()?;
            match jcode_sys::linkat(&dir, &tmp, &dir, &name) {
                Ok(()) => {
                    dir.sync_all()?;
                    Ok(true)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(error) => Err(error.into()),
            }
        })();
        if let Err(error) = jcode_sys::unlinkat(&dir, &tmp, 0)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn("Could not remove staged cloud metadata");
        }
        result
    }
    #[cfg(not(unix))]
    {
        bail!(
            "private publication of {} bytes to {} unsupported on this platform",
            bytes.len(),
            base.join(relative).display()
        )
    }
}

/// An advisory cross-process lock serializes read-modify-write of our private
/// maps. The lock inode is never replaced, unlike the atomically published data.
pub(super) fn lock_private(base: &Path, relative: &Path) -> Result<std::fs::File> {
    #[cfg(unix)]
    {
        let (dir, name) = open_parent(base, relative, true)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let file = loop {
            match jcode_sys::openat(
                &dir,
                &name,
                libc::O_RDWR
                    | libc::O_CREAT
                    | libc::O_NOFOLLOW
                    | libc::O_CLOEXEC
                    | libc::O_NONBLOCK,
                0o600,
            ) {
                Ok(file) => break file,
                Err(error) => {
                    ensure!(
                        matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::Interrupted
                        ) && std::time::Instant::now() < deadline,
                        "cannot open private state lock: {error}"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        ensure!(file.metadata()?.is_file(), "invalid private lock");
        while let Err(error) = jcode_sys::flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
            ensure!(
                matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ),
                "cannot lock private state: {error}"
            );
            ensure!(
                std::time::Instant::now() < deadline,
                "private state lock timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        bail!(
            "private state lock for {} unsupported on this platform",
            base.join(relative).display()
        )
    }
}

// Metadata and environment maps require replacement, but only in our private
// namespace. Anchored rename replaces a symlink itself, never follows it.
pub(super) fn replace_private(base: &Path, relative: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        ensure!(bytes.len() <= MAX_PAYLOAD_BYTES, "resource too large");
        let (dir, name) = open_parent(base, relative, true)?;
        let tmp = std::ffi::CString::new(format!(".jcode-env-{}", uuid::Uuid::new_v4()))?;
        let file = jcode_sys::openat(
            &dir,
            &tmp,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        );
        ensure!(file.is_ok(), "cannot stage metadata");
        let mut file = file?;
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            jcode_sys::renameat(&dir, &tmp, &dir, &name)?;
            dir.sync_all()?;
            Ok(())
        })();
        if let Err(error) = jcode_sys::unlinkat(&dir, &tmp, 0)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn("Could not remove staged cloud metadata");
        }
        result
    }
    #[cfg(not(unix))]
    {
        bail!(
            "private publication of {} bytes to {} unsupported on this platform",
            bytes.len(),
            base.join(relative).display()
        )
    }
}
