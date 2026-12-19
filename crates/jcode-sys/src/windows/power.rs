// Purpose: Read and write AC and battery lid actions for a saved power scheme.
// Invariants: Free the scheme returned by Windows and reactivate a modified scheme only if it is still current.
// Outbound module/file tree:
// crates/jcode-sys/src/windows/power.rs
// ├── external: std [runtime]
// └── external: windows-sys [runtime]
// Inbound consuming file tree:
// crates/jcode-sys/src/windows/power.rs
// ├── crates/jcode-companion/src/lid_override/backend.rs
// └── crates/jcode-sys/src/windows.rs
use std::io;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
use windows_sys::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
    PowerWriteACValueIndex, PowerWriteDCValueIndex,
};
use windows_sys::Win32::System::SystemServices::GUID_SYSTEM_BUTTON_SUBGROUP;
pub use windows_sys::core::GUID;

/// Power setting "Lid close action" (`LIDACTION`).
const GUID_LIDACTION: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);

fn check(code: u32, what: &str) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what} failed: {}",
            io::Error::from_raw_os_error(code as i32)
        )))
    }
}

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// The GUID of the active power scheme.
pub fn active_scheme() -> io::Result<GUID> {
    let mut ptr: *mut GUID = std::ptr::null_mut();
    // SAFETY: ptr is a valid out pointer; the API allocates with LocalAlloc.
    let code = unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &mut ptr) };
    check(code, "PowerGetActiveScheme")?;
    if ptr.is_null() {
        return Err(io::Error::other("PowerGetActiveScheme returned null"));
    }
    // SAFETY: on success ptr points to a valid GUID that we copy out and
    // then free exactly once.
    let scheme = unsafe { *ptr };
    // SAFETY: see above.
    unsafe {
        LocalFree(ptr.cast());
    }
    Ok(scheme)
}

/// Read the (AC, DC) lid close action of `scheme`.
pub fn read_lid_action(scheme: &GUID) -> io::Result<(u32, u32)> {
    let mut ac = 0u32;
    let mut dc = 0u32;
    // SAFETY: GUID pointers reference live values; out pointers are locals.
    let code = unsafe {
        PowerReadACValueIndex(
            std::ptr::null_mut(),
            scheme,
            &GUID_SYSTEM_BUTTON_SUBGROUP,
            &GUID_LIDACTION,
            &mut ac,
        )
    };
    check(code, "PowerReadACValueIndex")?;
    // SAFETY: as above.
    let code = unsafe {
        PowerReadDCValueIndex(
            std::ptr::null_mut(),
            scheme,
            &GUID_SYSTEM_BUTTON_SUBGROUP,
            &GUID_LIDACTION,
            &mut dc,
        )
    };
    check(code, "PowerReadDCValueIndex")?;
    Ok((ac, dc))
}

/// Write the lid close action of `scheme`, and re-apply the scheme if it
/// is still active so the change takes effect immediately. Restoring never
/// switches away from a plan the user picked in the meantime.
pub fn write_lid_action(scheme: &GUID, ac: u32, dc: u32) -> io::Result<()> {
    // SAFETY: all pointers reference live stack/static GUIDs.
    let code = unsafe {
        PowerWriteACValueIndex(
            std::ptr::null_mut(),
            scheme,
            &GUID_SYSTEM_BUTTON_SUBGROUP,
            &GUID_LIDACTION,
            ac,
        )
    };
    check(code, "PowerWriteACValueIndex")?;
    // SAFETY: as above.
    let code = unsafe {
        PowerWriteDCValueIndex(
            std::ptr::null_mut(),
            scheme,
            &GUID_SYSTEM_BUTTON_SUBGROUP,
            &GUID_LIDACTION,
            dc,
        )
    };
    check(code, "PowerWriteDCValueIndex")?;
    if !active_scheme().is_ok_and(|active| same(&active, scheme)) {
        return Ok(());
    }
    // SAFETY: scheme references a live GUID.
    let code = unsafe { PowerSetActiveScheme(std::ptr::null_mut(), scheme) };
    check(code, "PowerSetActiveScheme")
}
