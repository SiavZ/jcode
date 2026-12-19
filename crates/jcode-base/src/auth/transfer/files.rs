// Purpose: Read bounded stores and publish credentials through staged files anchored to a verified directory.
// Invariants: Refuse unsafe file types and symlink ancestors during publication and report post-commit sync failures without inviting another import.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// └── crates/jcode-base/src/auth/transfer/local.rs
use super::*;
use std::io::Read;

pub(super) fn read_store(path: &Path) -> Result<Vec<u8>, TransferError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            TransferError::Unavailable
        } else {
            TransferError::Io
        }
    })?;
    let metadata = file.metadata().map_err(|_| TransferError::Io)?;
    if !metadata.is_file() {
        return Err(TransferError::UnsafePath);
    }
    if metadata.len() > MAX_STORE_BYTES as u64 {
        return Err(TransferError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take((MAX_STORE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| TransferError::Io)?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(TransferError::TooLarge);
    }
    Ok(bytes)
}

#[cfg(not(unix))]
pub(super) fn secure_publish(_: &Path, _: &str, _: &[u8]) -> Result<(), TransferError> {
    // Do not pretend Unix permission bits enforce a private Windows ACL.
    Err(TransferError::UnsupportedPlatform)
}

#[cfg(unix)]
pub(super) fn secure_directory(home: &Path, create: bool) -> Result<std::fs::File, TransferError> {
    use std::ffi::CString;
    use std::fs::File;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;

    // Walk directory descriptors, never following symlinks, including ancestors.
    // Publication remains anchored even if a parent path is renamed concurrently.
    let start = if home.is_absolute() { c"/" } else { c"." };
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mut directory: File = jcode_sys::open(start, flags, 0).map_err(|_| TransferError::Io)?;
    let mut saw_component = false;
    for component in home.components() {
        let component = match component {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(component) => component,
            _ => return Err(TransferError::UnsafePath),
        };
        saw_component = true;
        let component =
            CString::new(component.as_bytes()).map_err(|_| TransferError::UnsafePath)?;
        let mut opened = jcode_sys::openat(&directory, &component, flags, 0);
        if create
            && let Err(error) = &opened
            && error.kind() == std::io::ErrorKind::NotFound
        {
            if let Err(error) = jcode_sys::mkdirat(&directory, &component, 0o700)
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(TransferError::Io);
            }
            opened = jcode_sys::openat(&directory, &component, flags, 0);
        }
        directory = match opened {
            Ok(next) => next,
            Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => {
                return Err(TransferError::Unavailable);
            }
            Err(_) => return Err(TransferError::UnsafePath),
        };
    }
    if !saw_component {
        return Err(TransferError::UnsafePath);
    }
    let metadata = directory.metadata().map_err(|_| TransferError::Io)?;
    if metadata.uid() != jcode_sys::geteuid() {
        return Err(TransferError::UnsafePath);
    }
    Ok(directory)
}

#[cfg(unix)]
pub(super) fn secure_publish(home: &Path, name: &str, bytes: &[u8]) -> Result<(), TransferError> {
    let directory = secure_directory(home, true)?;
    publish_in(&directory, name, bytes, false)
}

#[cfg(unix)]
pub(super) fn publish_in(
    directory: &std::fs::File,
    name: &str,
    bytes: &[u8],
    replace: bool,
) -> Result<(), TransferError> {
    use std::ffi::CString;
    use std::fs::File;
    use std::io::Write;
    let target = CString::new(name).map_err(|_| TransferError::UnsafePath)?;
    // lstat-style check rejects dangling symlinks, directories and malformed files
    // without reading any existing credentials. linkat below is the race guard.
    let exists =
        jcode_sys::exists_at_nofollow(directory, &target).map_err(|_| TransferError::Io)?;
    if exists && !replace {
        return Err(TransferError::ExistingStore);
    }
    jcode_sys::fchmod(directory, 0o700).map_err(|_| TransferError::Io)?;

    struct Staged<'a> {
        directory: &'a File,
        name: CString,
    }
    impl Drop for Staged<'_> {
        fn drop(&mut self) {
            if let Err(error) = jcode_sys::unlinkat(self.directory, &self.name, 0)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                crate::logging::warn("Could not remove staged credential transfer");
            }
        }
    }
    let temporary = CString::new(format!(".oauth-transfer-{}", uuid::Uuid::new_v4()))
        .map_err(|_| TransferError::Io)?;
    let mut file = jcode_sys::openat(
        directory,
        &temporary,
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0o600,
    )
    .map_err(|_| TransferError::Io)?;
    let staged = Staged {
        directory,
        name: temporary,
    };
    jcode_sys::fchmod(&file, 0o600).map_err(|_| TransferError::Io)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| TransferError::Io)?;
    // Hard-link creation is atomic and cannot replace an existing destination.
    let result = if replace {
        jcode_sys::renameat(directory, &staged.name, directory, &target)
    } else {
        jcode_sys::linkat(directory, &staged.name, directory, &target)
    };
    if let Err(error) = result {
        return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
            TransferError::ExistingStore
        } else {
            TransferError::Io
        });
    }
    drop(staged);
    // Publication has already committed. A directory sync failure must not imply
    // the credential was not installed, encouraging a retry or exposing a token.
    if directory.sync_all().is_err() {
        crate::logging::warn("Credential installed but directory sync failed");
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn read_in(
    directory: &std::fs::File,
    name: &str,
    private: bool,
) -> Result<Vec<u8>, TransferError> {
    use std::os::unix::fs::MetadataExt;
    let name = std::ffi::CString::new(name).map_err(|_| TransferError::UnsafePath)?;
    let file = jcode_sys::openat(
        directory,
        &name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        0,
    )
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            TransferError::Unavailable
        } else {
            TransferError::UnsafePath
        }
    })?;
    let metadata = file.metadata().map_err(|_| TransferError::Io)?;
    if !metadata.is_file()
        || metadata.uid() != jcode_sys::geteuid()
        || metadata.nlink() != 1
        || (private && metadata.mode() & 0o077 != 0)
    {
        return Err(TransferError::UnsafePath);
    }
    if metadata.len() > MAX_STORE_BYTES as u64 {
        return Err(TransferError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take((MAX_STORE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| TransferError::Io)?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(TransferError::TooLarge);
    }
    Ok(bytes)
}
