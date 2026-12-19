// Purpose: Apply owner-only access, query or terminate processes and manage console and execution state.
// Invariants: Close owned handles on drop and release allocated access control lists after applying them.
// Outbound module/file tree:
// crates/jcode-sys/src/windows.rs
// ├── crates/jcode-sys/src/windows/overlapped.rs
// ├── crates/jcode-sys/src/windows/power.rs
// ├── crates/jcode-sys/src/windows_part_01.rs
// ├── external: std [runtime]
// └── external: windows-sys [runtime]
// Inbound consuming file tree:
// crates/jcode-sys/src/windows.rs
// ├── crates/jcode-core/src/console.rs
// ├── crates/jcode-core/src/fs.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── crates/jcode-sys/src/windows_part_01.rs
// └── crates/jcode-transport/src/windows.rs
//! Win32 FFI behind safe wrappers.
//!
//! Every function here owns the handles and buffers it hands to the OS, so
//! callers never touch raw pointers.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, LocalFree, STILL_ACTIVE};

/// Inherit flags for [`set_owner_only_acl`].
pub use windows_sys::Win32::Security::{ACE_FLAGS, SUB_CONTAINERS_AND_OBJECTS_INHERIT};

/// Closes a handle on drop.
struct OwnedRawHandle(HANDLE);

impl Drop for OwnedRawHandle {
    fn drop(&mut self) {
        // SAFETY: the wrapper is only built from a valid handle the OS returned
        // to us, and it is closed exactly once here.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Replace the DACL of `path` with one protected full-control ACE for the
/// current process user. `inheritance` controls ACE propagation to new
/// children (0 for files).
pub fn set_owner_only_acl(path: &Path, inheritance: ACE_FLAGS) -> io::Result<()> {
    use windows_sys::Win32::Security::Authorization::{
        EXPLICIT_ACCESS_W, SET_ACCESS, SetEntriesInAclW, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetTokenInformation, InitializeSecurityDescriptor,
        PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED, SECURITY_DESCRIPTOR,
        SetFileSecurityW, SetSecurityDescriptorControl, SetSecurityDescriptorDacl, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut raw_token = null_mut();
    // SAFETY: GetCurrentProcess returns a pseudo-handle; raw_token is a valid
    // out pointer for the duration of the call.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = OwnedRawHandle(raw_token);

    let mut needed = 0u32;
    // SAFETY: a null buffer of length 0 is the documented size query.
    unsafe {
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    // TOKEN_USER contains pointer-aligned data followed by its SID. A usize
    // buffer gives the cast the alignment required by the Windows ABI.
    let word = std::mem::size_of::<usize>();
    let mut token_user = vec![0usize; (needed as usize).div_ceil(word)];
    // SAFETY: the buffer is at least `needed` bytes and lives across the call.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            token_user.as_mut_ptr().cast::<c_void>(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so the aligned buffer holds a TOKEN_USER
    // whose SID pointer points into the same buffer, which outlives `user`.
    let user = unsafe { &*(token_user.as_ptr().cast::<TOKEN_USER>()) };

    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: GENERIC_ALL,
        grfAccessMode: SET_ACCESS,
        grfInheritance: inheritance,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: 0,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user.User.Sid.cast::<u16>(),
        },
    };
    let mut acl = null_mut();
    // SAFETY: `access` is a valid single entry; acl is a valid out pointer.
    let acl_status = unsafe { SetEntriesInAclW(1, &access, null(), &mut acl) };
    if acl_status != 0 {
        return Err(io::Error::from_raw_os_error(acl_status as i32));
    }

    // SetNamedSecurityInfoW propagates inheritable ACEs to existing children,
    // turning an auth.json write into a permission walk of the entire home.
    // SetFileSecurityW changes only this object.
    let apply = || -> io::Result<()> {
        // SAFETY: SECURITY_DESCRIPTOR is plain data; zero is a valid initial state.
        let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let descriptor_ptr = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast::<c_void>();
        // SAFETY: descriptor_ptr points to a live, writable descriptor.
        // SECURITY_DESCRIPTOR_REVISION is 1 in the Windows ABI.
        if unsafe { InitializeSecurityDescriptor(descriptor_ptr, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: descriptor is initialized and acl stays alive until LocalFree below.
        if unsafe { SetSecurityDescriptorDacl(descriptor_ptr, 1, acl, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: descriptor is initialized.
        if unsafe {
            SetSecurityDescriptorControl(descriptor_ptr, SE_DACL_PROTECTED, SE_DACL_PROTECTED)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let wide_path = wide_null(path);
        // SAFETY: wide_path is NUL-terminated and descriptor is fully set up.
        if unsafe {
            SetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor_ptr,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    };
    let result = apply();
    // SAFETY: acl was allocated by SetEntriesInAclW and is freed exactly once.
    unsafe {
        LocalFree(acl.cast::<c_void>());
    }
    result
}

/// Memory counters of the current process.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemoryCounters {
    pub working_set_bytes: u64,
    pub peak_working_set_bytes: u64,
    pub private_bytes: u64,
}

/// Query `GetProcessMemoryInfo` for the current process.
pub fn current_process_memory() -> io::Result<ProcessMemoryCounters> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: this C structure contains only integer fields, so zero is valid.
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: GetCurrentProcess returns a pseudo-handle (not closed). The API
    // accepts the EX structure through the base pointer with its full size.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ProcessMemoryCounters {
        working_set_bytes: counters.WorkingSetSize as u64,
        peak_working_set_bytes: counters.PeakWorkingSetSize as u64,
        private_bytes: counters.PrivateUsage as u64,
    })
}

fn open_process(access: u32, pid: u32) -> io::Result<OwnedRawHandle> {
    use windows_sys::Win32::System::Threading::OpenProcess;
    // SAFETY: integer arguments only; the returned handle is checked and owned.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(OwnedRawHandle(handle))
    }
}

/// Whether process `pid` exists and has not exited.
pub fn is_process_running(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let Ok(handle) = open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid) else {
        return false;
    };
    let mut exit_code = 0u32;
    // SAFETY: handle is valid and owned; exit_code is a valid out pointer.
    let ok = unsafe { GetExitCodeProcess(handle.0, &mut exit_code) };
    ok != 0 && exit_code == STILL_ACTIVE as u32
}

/// Terminate process `pid` with `exit_code`.
pub fn terminate_process(pid: u32, exit_code: u32) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::{PROCESS_TERMINATE, TerminateProcess};
    let handle = open_process(PROCESS_TERMINATE, pid)?;
    // SAFETY: handle is valid, owned, and opened with PROCESS_TERMINATE.
    if unsafe { TerminateProcess(handle.0, exit_code) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Enable ANSI escape processing on the stderr console. Returns whether VT
/// processing is active afterwards.
pub fn enable_stderr_vt_processing() -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        CONSOLE_MODE, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle,
        STD_ERROR_HANDLE, SetConsoleMode,
    };
    // SAFETY: GetStdHandle takes an integer and returns a borrowed handle.
    let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut mode: CONSOLE_MODE = 0;
    // SAFETY: handle is a valid std handle; mode is a valid out pointer.
    if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
        return false;
    }
    if mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 {
        return true;
    }
    // SAFETY: handle is a valid console handle; mode is an integer.
    unsafe { SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0 }
}

/// Call `SetThreadExecutionState(flags)` for the current thread. Returns the
/// previous state, or the OS error if the call failed.
pub fn set_thread_execution_state(flags: u32) -> io::Result<u32> {
    use windows_sys::Win32::System::Power::SetThreadExecutionState;
    // SAFETY: integer argument only; affects only this thread's power request.
    let previous = unsafe { SetThreadExecutionState(flags) };
    if previous == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(previous)
    }
}

/// Overlapped (asynchronous) I/O on a handle opened with
/// `FILE_FLAG_OVERLAPPED`, exposed as blocking calls.
pub mod overlapped;

/// Global launch hotkeys: a single-instance mutex, `RegisterHotKey`, a
/// low-level keyboard hook for the Copilot key, and the thread message loop.
/// All types are thread-affine: create and drop them on the listener thread.
#[path = "windows_part_01.rs"]
pub mod hotkey;

/// Power-plan settings: the active scheme and the lid close action.
pub mod power;
