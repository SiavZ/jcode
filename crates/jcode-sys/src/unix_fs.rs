// Purpose: Wrap descriptor-relative filesystem operations, locking, duplication and flags.
// Invariants: Use owned descriptors for successful opens and check file identity before changing a potentially reused descriptor.
// Outbound module/file tree:
// crates/jcode-sys/src/unix_fs.rs
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── crates/jcode-sys/src/linux/evdev.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/global/hotkey/tests/fixtures.rs
// └── crates/jcode-voice/src/speech/http.rs
//! File-descriptor and directory-relative filesystem calls.
//!
//! Each wrapper passes only live descriptors (borrowed through [`AsFd`]) and
//! NUL-terminated [`CStr`] paths, so the kernel never sees a dangling pointer.
//! Descriptors returned by the kernel are wrapped in owning types immediately.

use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

/// `flock(2)`. `operation` is a `libc::LOCK_*` combination.
pub fn flock(fd: impl AsFd, operation: i32) -> io::Result<()> {
    // SAFETY: flock takes a descriptor and integer flags and touches no memory.
    check(unsafe { libc::flock(fd.as_fd().as_raw_fd(), operation) }).map(drop)
}

/// Non-blocking exclusive lock. `Ok(false)` means another holder has it.
pub fn try_lock_exclusive(fd: impl AsFd) -> io::Result<bool> {
    match flock(fd, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(err) => Err(err),
    }
}

/// `open(2)` returning an owned file.
pub fn open(path: &CStr, flags: i32, mode: u32) -> io::Result<File> {
    // SAFETY: `path` is NUL-terminated and outlives the call. The variadic mode
    // is passed as c_uint, as the C ABI promotes it.
    let fd = check(unsafe { libc::open(path.as_ptr(), flags, mode as libc::c_uint) })?;
    // SAFETY: a successful open returns a fresh descriptor nobody else owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// `openat(2)` relative to `dir`, returning an owned file.
pub fn openat(dir: impl AsFd, name: &CStr, flags: i32, mode: u32) -> io::Result<File> {
    // SAFETY: `dir` is a live descriptor and `name` is NUL-terminated.
    let fd = check(unsafe {
        libc::openat(
            dir.as_fd().as_raw_fd(),
            name.as_ptr(),
            flags,
            mode as libc::c_uint,
        )
    })?;
    // SAFETY: a successful openat returns a fresh descriptor nobody else owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// `mkdirat(2)`.
pub fn mkdirat(dir: impl AsFd, name: &CStr, mode: u32) -> io::Result<()> {
    // SAFETY: live descriptor and NUL-terminated name.
    check(unsafe { libc::mkdirat(dir.as_fd().as_raw_fd(), name.as_ptr(), mode as libc::mode_t) })
        .map(drop)
}

/// Whether `name` exists in `dir` without following a final symlink
/// (`fstatat` with `AT_SYMLINK_NOFOLLOW`). `Ok(false)` only for `ENOENT`.
pub fn exists_at_nofollow(dir: impl AsFd, name: &CStr) -> io::Result<bool> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `stat` is writable for a full `struct stat`, which is all
    // fstatat writes. The result is never read, so it need not be initialized.
    let rc = unsafe {
        libc::fstatat(
            dir.as_fd().as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    match check(rc) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// `fchmod(2)`.
pub fn fchmod(fd: impl AsFd, mode: u32) -> io::Result<()> {
    // SAFETY: integer arguments only.
    check(unsafe { libc::fchmod(fd.as_fd().as_raw_fd(), mode as libc::mode_t) }).map(drop)
}

/// `unlinkat(2)`. `flags` may be `libc::AT_REMOVEDIR`.
pub fn unlinkat(dir: impl AsFd, name: &CStr, flags: i32) -> io::Result<()> {
    // SAFETY: live descriptor and NUL-terminated name.
    check(unsafe { libc::unlinkat(dir.as_fd().as_raw_fd(), name.as_ptr(), flags) }).map(drop)
}

/// `renameat(2)`. Replaces `to` atomically (a symlink is replaced, not followed).
pub fn renameat(from_dir: impl AsFd, from: &CStr, to_dir: impl AsFd, to: &CStr) -> io::Result<()> {
    // SAFETY: live descriptors and NUL-terminated names.
    check(unsafe {
        libc::renameat(
            from_dir.as_fd().as_raw_fd(),
            from.as_ptr(),
            to_dir.as_fd().as_raw_fd(),
            to.as_ptr(),
        )
    })
    .map(drop)
}

/// `linkat(2)` without flags. Never replaces an existing `to`.
pub fn linkat(from_dir: impl AsFd, from: &CStr, to_dir: impl AsFd, to: &CStr) -> io::Result<()> {
    // SAFETY: live descriptors and NUL-terminated names.
    check(unsafe {
        libc::linkat(
            from_dir.as_fd().as_raw_fd(),
            from.as_ptr(),
            to_dir.as_fd().as_raw_fd(),
            to.as_ptr(),
            0,
        )
    })
    .map(drop)
}

/// Set or clear `FD_CLOEXEC` on a raw descriptor. Async-signal-safe (only
/// `fcntl`), so usable inside `pre_exec` on a descriptor number known to be
/// open in the child.
pub fn set_cloexec_raw(fd: RawFd, cloexec: bool) -> io::Result<()> {
    // SAFETY: F_GETFD takes no pointer argument.
    let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFD) })?;
    let flags = if cloexec {
        flags | libc::FD_CLOEXEC
    } else {
        flags & !libc::FD_CLOEXEC
    };
    // SAFETY: F_SETFD takes an integer flag argument.
    check(unsafe { libc::fcntl(fd, libc::F_SETFD, flags) }).map(drop)
}

/// Mark an optional inherited descriptor close-on-exec only when its file
/// identity matches. Missing/uninspectable descriptors are left alone; only
/// failure to set flags on the matching descriptor is an error. Uses only
/// allocation-free, async-signal-safe syscalls for `pre_exec`.
pub fn set_cloexec_if_matches_raw(fd: RawFd, device: u64, inode: u64) -> io::Result<()> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: stat points to writable storage for a complete struct stat.
    if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
        return Ok(());
    }
    // SAFETY: fstat succeeded; zeroed storage also initializes any padding.
    let stat = unsafe { stat.assume_init() };
    // dev_t/ino_t widths differ across Unix targets; preserve the full u64 identity.
    #[allow(clippy::unnecessary_cast)]
    if stat.st_dev as u64 != device || stat.st_ino as u64 != inode {
        return Ok(());
    }
    // SAFETY: F_GETFD takes an integer descriptor and no pointer argument.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Ok(());
    }
    // SAFETY: F_SETFD takes only the descriptor and integer flags.
    check(unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) }).map(drop)
}

/// Set or clear `FD_CLOEXEC`.
pub fn set_cloexec(fd: impl AsFd, cloexec: bool) -> io::Result<()> {
    set_cloexec_raw(fd.as_fd().as_raw_fd(), cloexec)
}

/// Set `O_NONBLOCK` on a descriptor.
pub fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let fd = fd.as_fd().as_raw_fd();
    // SAFETY: F_GETFL takes no pointer argument.
    let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFL) })?;
    // SAFETY: F_SETFL takes an integer flag argument.
    check(unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) }).map(drop)
}

/// Duplicate `fd` to the lowest free descriptor `>= min`, with `FD_CLOEXEC`.
pub fn dup_cloexec_at_least(fd: impl AsFd, min: RawFd) -> io::Result<File> {
    // SAFETY: F_DUPFD_CLOEXEC takes an integer argument.
    let new = check(unsafe { libc::fcntl(fd.as_fd().as_raw_fd(), libc::F_DUPFD_CLOEXEC, min) })?;
    // SAFETY: fcntl returned a fresh descriptor nobody else owns.
    Ok(unsafe { File::from_raw_fd(new) })
}

/// Duplicate `fd` (`dup(2)`), returning an owned file.
pub fn dup(fd: impl AsFd) -> io::Result<File> {
    // SAFETY: integer argument only.
    let new = check(unsafe { libc::dup(fd.as_fd().as_raw_fd()) })?;
    // SAFETY: dup returned a fresh descriptor nobody else owns.
    Ok(unsafe { File::from_raw_fd(new) })
}

/// An owned duplicate of standard output, writable without std's buffering.
pub fn dup_stdout() -> io::Result<File> {
    dup(io::stdout())
}

/// `dup2(2)` on raw descriptor numbers. Async-signal-safe for `pre_exec`.
/// Replaces whatever `to` referred to, so only use it where `to` is reserved.
pub fn dup2_raw(from: RawFd, to: RawFd) -> io::Result<()> {
    // SAFETY: integer arguments only; dup2 dereferences no memory.
    check(unsafe { libc::dup2(from, to) }).map(drop)
}

/// Bytes available to unprivileged users on the filesystem holding `path`.
pub fn statvfs_available_bytes(path: &CStr) -> io::Result<u64> {
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: NUL-terminated path, and `stat` is writable for a full struct.
    check(unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) })?;
    // SAFETY: statvfs fully initializes the struct on success.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn directory_relative_operations() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::ffi::CString::new(dir.path().to_str().unwrap()).unwrap();
        let d = open(
            &path,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            0,
        )
        .unwrap();
        mkdirat(&d, c"sub", 0o700).unwrap();
        assert_eq!(
            mkdirat(&d, c"sub", 0o700).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(exists_at_nofollow(&d, c"sub").unwrap());
        assert!(!exists_at_nofollow(&d, c"missing").unwrap());
        let mut f = openat(
            &d,
            c"a",
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC,
            0o600,
        )
        .unwrap();
        f.write_all(b"hi").unwrap();
        fchmod(&f, 0o600).unwrap();
        linkat(&d, c"a", &d, c"b").unwrap();
        assert_eq!(
            linkat(&d, c"a", &d, c"b").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        renameat(&d, c"b", &d, c"c").unwrap();
        let mut s = String::new();
        openat(&d, c"c", libc::O_RDONLY, 0)
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "hi");
        unlinkat(&d, c"a", 0).unwrap();
        unlinkat(&d, c"sub", libc::AT_REMOVEDIR).unwrap();
        assert!(openat(&d, c"a", libc::O_RDONLY, 0).is_err());
        assert!(statvfs_available_bytes(&path).unwrap() > 0);
    }

    #[test]
    fn locks_and_fd_flags() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("lock");
        let a = File::create(&p).unwrap();
        let b = File::open(&p).unwrap();
        assert!(try_lock_exclusive(&a).unwrap());
        assert!(!try_lock_exclusive(&b).unwrap());
        flock(&a, libc::LOCK_UN).unwrap();
        assert!(try_lock_exclusive(&b).unwrap());

        set_cloexec(&a, false).unwrap();
        set_cloexec(&a, true).unwrap();
        set_nonblocking(&a).unwrap();
        let high = dup_cloexec_at_least(&a, 64).unwrap();
        assert!(high.as_raw_fd() >= 64);
        let copy = dup(&a).unwrap();
        dup2_raw(a.as_raw_fd(), copy.as_raw_fd()).unwrap();
        assert!(dup_stdout().is_ok());
    }

    #[test]
    fn conditional_cloexec_preserves_other_files_and_accepts_absence() {
        use std::os::unix::fs::MetadataExt;
        assert!(set_cloexec_if_matches_raw(-1, 0, 0).is_ok());
        let file = tempfile::tempfile().unwrap();
        let metadata = file.metadata().unwrap();
        set_cloexec(&file, false).unwrap();
        set_cloexec_if_matches_raw(file.as_raw_fd(), metadata.dev(), metadata.ino() ^ 1).unwrap();
        // SAFETY: F_GETFD takes only this owned live descriptor.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0);
        assert_eq!(flags & libc::FD_CLOEXEC, 0);
        set_cloexec_if_matches_raw(file.as_raw_fd(), metadata.dev(), metadata.ino()).unwrap();
        // SAFETY: F_GETFD takes only this owned live descriptor.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0);
        assert_ne!(flags & libc::FD_CLOEXEC, 0);
    }
}
