// Purpose: Submit gated file transfers and wait for asynchronous completion or cancellation.
// Invariants: Keep the event, buffer and OVERLAPPED storage alive until pending I/O has drained, including during unwinding.
// Outbound module/file tree:
// crates/jcode-sys/src/windows/overlapped.rs
// ├── external: std [runtime]
// └── external: windows-sys [runtime]
// Inbound consuming file tree:
// crates/jcode-sys/src/windows/overlapped.rs
// └── crates/jcode-sys/src/windows.rs
use std::cell::UnsafeCell;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NOT_FOUND, ERROR_OPERATION_ABORTED, WAIT_FAILED,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
pub use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// The buffer for one transfer.
pub enum Transfer<'b> {
    Read(&'b mut [u8]),
    Write(&'b [u8]),
}

/// What the caller's gate decided while holding its submission lock.
pub enum Gate<G> {
    /// Start the transfer. `guard` is dropped right after submission.
    Proceed { guard: G, timeout: Option<Duration> },
    /// Do not start anything.
    Skip,
}

/// Cancel every pending I/O request on `file` issued by any thread.
/// Succeeds when there was nothing to cancel.
pub fn cancel_all(file: &std::fs::File) -> io::Result<()> {
    // SAFETY: the handle is borrowed from a live File; a null OVERLAPPED
    // pointer means "all requests", which touches no caller memory.
    if unsafe { CancelIoEx(file.as_raw_handle(), std::ptr::null()) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
            return Err(error);
        }
    }
    Ok(())
}

/// Run one overlapped read or write to completion.
///
/// `gate` runs after per-operation resources exist and before submission,
/// so a caller can hold a lock across its shutdown check and the submit.
/// Returns `Ok(None)` if the gate skipped. A read timeout cancels the
/// request and reports `TimedOut`. The OVERLAPPED, event, and buffer are
/// all owned by this stack frame, and completion is always awaited before
/// it returns or unwinds, so the kernel never writes into freed memory.
pub fn transfer<G>(
    file: &std::fs::File,
    transfer: Transfer<'_>,
    gate: impl FnOnce() -> io::Result<Gate<G>>,
) -> io::Result<Option<usize>> {
    let mut operation = Operation::new(file)?;
    let (guard, timeout) = match gate()? {
        Gate::Proceed { guard, timeout } => (guard, timeout),
        Gate::Skip => return Ok(None),
    };
    let handle = file.as_raw_handle();
    let overlapped = operation.overlapped.get();
    let started = match transfer {
        Transfer::Read(buf) => {
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: buf and overlapped outlive the request, because
            // `operation` waits for completion before this frame ends.
            unsafe {
                ReadFile(
                    handle,
                    buf.as_mut_ptr(),
                    len,
                    std::ptr::null_mut(),
                    overlapped,
                )
            }
        }
        Transfer::Write(buf) => {
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: as above, for a read-only buffer.
            unsafe { WriteFile(handle, buf.as_ptr(), len, std::ptr::null_mut(), overlapped) }
        }
    };
    if started == 0 {
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(code) if code == ERROR_IO_PENDING as i32 => operation.pending = true,
            // Message-mode reads may complete with a valid short buffer.
            Some(code) if code == ERROR_MORE_DATA as i32 => {}
            _ => return Err(error),
        }
    }
    drop(guard);
    operation.complete(timeout).map(Some)
}

/// RAII cancellation is essential: even an error waiting for the event must
/// drain pending I/O before its OVERLAPPED, event, or buffer is freed.
struct Operation<'a> {
    handle: &'a std::fs::File,
    event: OwnedHandle,
    // The kernel mutates this while requests are pending. Never
    // manufacture a Rust reference to the contents during that time.
    overlapped: Box<UnsafeCell<OVERLAPPED>>,
    pending: bool,
}

impl<'a> Operation<'a> {
    fn new(handle: &'a std::fs::File) -> io::Result<Self> {
        // A distinct manual-reset event per operation permits simultaneous
        // reads and writes on the same handle.
        // SAFETY: null security attributes and name are permitted.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: event is a fresh, valid handle that nothing else owns.
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        // SAFETY: OVERLAPPED is plain data; all-zero is its documented init.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = event.as_raw_handle();
        Ok(Self {
            handle,
            event,
            overlapped: Box::new(UnsafeCell::new(overlapped)),
            pending: false,
        })
    }

    fn cancel(&self) {
        // Cancellation can race normal completion (ERROR_NOT_FOUND). Either
        // way GetOverlappedResult must observe completion before cleanup.
        // SAFETY: handle and overlapped are alive; CancelIoEx only reads
        // the OVERLAPPED address as a request identifier.
        unsafe { CancelIoEx(self.handle.as_raw_handle(), self.overlapped.get()) };
    }

    fn complete(&mut self, timeout: Option<Duration>) -> io::Result<usize> {
        let mut timed_out = false;
        if self.pending
            && let Some(timeout) = timeout
        {
            let start = Instant::now();
            loop {
                // Round up sub-millisecond waits and never turn a finite
                // timeout into INFINITE. Long timeouts wait in chunks.
                let remaining = timeout.saturating_sub(start.elapsed());
                let millis = if remaining.is_zero() {
                    0
                } else {
                    remaining
                        .as_millis()
                        .saturating_add(1)
                        .min(u128::from(u32::MAX - 1)) as u32
                };
                // SAFETY: the event handle is owned by self and alive.
                let result = unsafe { WaitForSingleObject(self.event.as_raw_handle(), millis) };
                match result {
                    WAIT_OBJECT_0 => break,
                    WAIT_TIMEOUT if start.elapsed() < timeout => continue,
                    WAIT_TIMEOUT => {
                        timed_out = true;
                        self.cancel();
                        break;
                    }
                    WAIT_FAILED => return Err(io::Error::last_os_error()),
                    _ => return Err(io::Error::other("unexpected overlapped wait result")),
                }
            }
        }
        let mut transferred = 0;
        // Even after CancelIoEx, wait for terminal completion. Windows does
        // not promise cancellation is instantaneous, so abandoning this
        // wait at a deadline would leave the kernel using freed memory.
        // SAFETY: handle and overlapped are alive; bWait=1 blocks until the
        // request is finished, after which the kernel no longer uses them.
        let succeeded = unsafe {
            GetOverlappedResult(
                self.handle.as_raw_handle(),
                self.overlapped.get(),
                &mut transferred,
                1,
            )
        };
        self.pending = false;
        if succeeded != 0 {
            return Ok(transferred as usize);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(code) if code == ERROR_MORE_DATA as i32 => Ok(transferred as usize),
            Some(code) if code == ERROR_OPERATION_ABORTED as i32 => Err(if timed_out {
                io::Error::new(io::ErrorKind::TimedOut, "overlapped read timed out")
            } else {
                io::Error::new(io::ErrorKind::Interrupted, "overlapped operation canceled")
            }),
            _ => Err(error),
        }
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if self.pending {
            self.cancel();
            if let Err(error) = self.complete(None)
                && error.kind() != io::ErrorKind::Interrupted
            {
                eprintln!("Overlapped I/O cleanup failed: {error}");
            }
        }
    }
}
