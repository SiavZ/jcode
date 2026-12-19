// Purpose: Wrap inotify, process descriptors, peer identity, process controls and GNU allocator functions.
// Invariants: Own newly returned descriptors and tolerate a missing mallinfo2 symbol on older glibc versions.
// Outbound module/file tree:
// crates/jcode-sys/src/linux.rs
// ├── crates/jcode-sys/src/linux/evdev.rs
// ├── crates/jcode-sys/src/unix_io.rs
// ├── external: glibc [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-sys/src/linux.rs
// ├── crates/jcode-harness-api-server/src/allocator.rs
// ├── crates/jcode-sys/src/lib.rs
// └── scripts/miri_jcode_sys.sh
//! Linux-only interfaces: inotify, pidfds, prctl, socket peer credentials,
//! evdev input devices and glibc allocator controls.

use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

/// An inotify instance (`IN_CLOEXEC`). The descriptor closes on drop.
#[derive(Debug)]
pub struct Inotify(OwnedFd);

/// One decoded inotify event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InotifyEvent {
    pub wd: i32,
    pub mask: u32,
    /// Entry name inside the watched directory, without NUL padding.
    pub name: Vec<u8>,
}

impl Inotify {
    pub fn new() -> io::Result<Self> {
        // SAFETY: integer flag argument only.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh descriptor exclusively owned by this value.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// Watch `path` for `mask` events. Returns the watch descriptor.
    pub fn add_watch(&self, path: &Path, mask: u32) -> io::Result<i32> {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        // SAFETY: live descriptor and NUL-terminated path.
        let wd = unsafe { libc::inotify_add_watch(self.0.as_raw_fd(), path.as_ptr(), mask) };
        if wd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(wd)
        }
    }

    /// Read one batch of events, using `buf` as scratch space. Blocks unless
    /// a prior poll reported readiness. An empty result means EOF.
    pub fn read_events(&self, buf: &mut [u8]) -> io::Result<Vec<InotifyEvent>> {
        let n = crate::read(&self.0, buf)?;
        Ok(parse_inotify_events(&buf[..n]))
    }
}

impl AsFd for Inotify {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// Decode a buffer of `struct inotify_event` records without unsafe casts.
pub fn parse_inotify_events(bytes: &[u8]) -> Vec<InotifyEvent> {
    const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
    let mut out = Vec::new();
    let mut off = 0;
    while let Some(header) = bytes.get(off..).and_then(<[u8]>::first_chunk::<HEADER>) {
        let word =
            |at| u32::from_ne_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
        let wd = word(0usize) as i32;
        let mask = word(4);
        let len = word(12) as usize;
        let end = (off + HEADER).saturating_add(len).min(bytes.len());
        let raw = &bytes[off + HEADER..end];
        let name_len = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        out.push(InotifyEvent {
            wd,
            mask,
            name: raw[..name_len].to_vec(),
        });
        off = end;
    }
    out
}

/// `pidfd_open(2)`: a descriptor that names `pid` without PID-reuse races.
pub fn pidfd_open(pid: i32) -> io::Result<OwnedFd> {
    // SAFETY: integer arguments only.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh descriptor exclusively owned by the caller.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

/// `pidfd_send_signal(2)` with no siginfo.
pub fn pidfd_send_signal(pidfd: impl AsFd, signal: i32) -> io::Result<()> {
    // SAFETY: live descriptor, integer signal, null siginfo (allowed), no flags.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_fd().as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Ask the kernel to send `signal` to this process when its parent thread
/// exits (`PR_SET_PDEATHSIG`). Async-signal-safe, so usable in `pre_exec`.
pub fn set_parent_death_signal(signal: i32) -> io::Result<()> {
    // SAFETY: PR_SET_PDEATHSIG takes the signal as a scalar argument.
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, signal as libc::c_ulong) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Set the calling thread's name (`PR_SET_NAME`), truncated to 15 bytes.
/// On the main thread this is the name `killall` and `top` match.
pub fn set_thread_name(name: &str) {
    let mut buf = [0u8; 16];
    let len = name.len().min(buf.len() - 1);
    buf[..len].copy_from_slice(&name.as_bytes()[..len]);
    // SAFETY: `buf` is NUL-terminated and outlives the call; prctl copies it.
    unsafe { libc::prctl(libc::PR_SET_NAME, buf.as_ptr(), 0, 0, 0) };
}

/// PID of the process on the other end of a connected Unix socket.
pub fn peer_pid(socket: impl AsFd) -> io::Result<i32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid and sized for SO_PEERCRED.
    let rc = unsafe {
        libc::getsockopt(
            socket.as_fd().as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.pid)
}

/// Linux evdev input-device ioctls with fixed, checked layouts.
pub mod evdev;

/// glibc `mallinfo2` totals, if the running glibc provides it (2.33+).
#[cfg(target_env = "gnu")]
#[derive(Debug, Clone, Copy, Default)]
pub struct Mallinfo2 {
    pub arena: usize,
    pub ordblks: usize,
    pub hblkhd: usize,
    pub uordblks: usize,
    pub fordblks: usize,
    pub keepcost: usize,
}

#[cfg(target_env = "gnu")]
pub fn mallinfo2() -> Option<Mallinfo2> {
    #[repr(C)]
    struct Raw {
        arena: libc::size_t,
        ordblks: libc::size_t,
        smblks: libc::size_t,
        hblks: libc::size_t,
        hblkhd: libc::size_t,
        usmblks: libc::size_t,
        fsmblks: libc::size_t,
        uordblks: libc::size_t,
        fordblks: libc::size_t,
        keepcost: libc::size_t,
    }
    type Fn = unsafe extern "C" fn() -> Raw;
    static SYM: std::sync::OnceLock<Option<Fn>> = std::sync::OnceLock::new();
    let f = (*SYM.get_or_init(|| {
        // SAFETY: NUL-terminated literal; RTLD_DEFAULT searches loaded glibc.
        let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"mallinfo2".as_ptr()) };
        if sym.is_null() {
            None
        } else {
            // SAFETY: glibc's mallinfo2 has exactly this signature.
            Some(unsafe { std::mem::transmute::<*mut libc::c_void, Fn>(sym) })
        }
    }))?;
    // SAFETY: mallinfo2 takes no arguments and returns the struct by value.
    let raw = unsafe { f() };
    Some(Mallinfo2 {
        arena: raw.arena,
        ordblks: raw.ordblks,
        hblkhd: raw.hblkhd,
        uordblks: raw.uordblks,
        fordblks: raw.fordblks,
        keepcost: raw.keepcost,
    })
}

/// Cap glibc malloc arenas. Call before spawning threads.
#[cfg(target_env = "gnu")]
pub fn set_malloc_arena_max(max: i32) {
    // SAFETY: mallopt only adjusts allocator parameters.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, max) };
}

/// Return free heap pages to the OS. `true` if any memory was released.
#[cfg(target_env = "gnu")]
pub fn malloc_trim() -> bool {
    // SAFETY: malloc_trim is thread-safe and only releases free pages.
    unsafe { libc::malloc_trim(0) == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inotify_reports_created_file() {
        let dir = tempfile::tempdir().unwrap();
        let inotify = Inotify::new().unwrap();
        let wd = inotify.add_watch(dir.path(), libc::IN_CREATE).unwrap();
        assert!(
            inotify
                .add_watch(&dir.path().join("missing"), libc::IN_CREATE)
                .is_err()
        );
        std::fs::write(dir.path().join("hello"), b"").unwrap();
        assert!(crate::poll_readable(&inotify, 2000).unwrap());
        let mut buf = vec![0u8; 4096];
        let events = inotify.read_events(&mut buf).unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.wd == wd && e.mask & libc::IN_CREATE != 0 && e.name == b"hello")
        );
    }

    #[test]
    fn pidfd_and_prctl() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let fd = pidfd_open(child.id() as i32).unwrap();
        pidfd_send_signal(&fd, libc::SIGKILL).unwrap();
        assert!(crate::poll_readable(&fd, 5000).unwrap());
        child.wait().unwrap();

        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("true");
        // SAFETY: the closure only calls async-signal-safe prctl.
        unsafe { command.pre_exec(|| set_parent_death_signal(libc::SIGKILL)) };
        assert!(command.status().unwrap().success());
        std::thread::spawn(|| set_thread_name("jcode-sys-test-long-name"))
            .join()
            .unwrap();
    }

    #[test]
    fn peer_pid_of_socketpair_is_self() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(peer_pid(&a).unwrap(), std::process::id() as i32);
    }

    #[cfg(target_env = "gnu")]
    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot call glibc allocator controls")]
    fn allocator_controls() {
        let _ = mallinfo2();
        malloc_trim();
    }
}
