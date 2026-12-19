// Purpose: Read and restore file ownership and discretionary access controls for Windows checkpoints.
// Invariants: Validate self-relative descriptors and bound buffers before passing data to Windows security APIs.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_windows.rs
// ├── external: std [runtime]
// └── external: windows_sys [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history_windows.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_tests/permissions.rs
// └── crates/jcode-base/src/file_history_windows_owner_tests.rs
use std::{ffi::c_void, io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetFileSecurityW, OWNER_SECURITY_INFORMATION, SetFileSecurityW,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

const FILE_SECURITY: u32 = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;

fn validated_descriptor(bytes: &[u8]) -> io::Result<Vec<u32>> {
    if bytes.len() < 20 || bytes[0] != 1 || bytes[3] & 0x80 == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid self-relative security descriptor header",
        ));
    }
    let len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut aligned = vec![0u32; bytes.len().div_ceil(4)];
    for (word, chunk) in aligned.iter_mut().zip(bytes.chunks(4)) {
        let mut raw = [0; 4];
        raw[..chunk.len()].copy_from_slice(chunk);
        *word = u32::from_ne_bytes(raw);
    }
    // SAFETY: this terminated constant names the already-loaded user-mode runtime.
    let module = unsafe { GetModuleHandleW(windows_sys::w!("ntdll.dll")) };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: module is a live borrowed module, and the export name is terminated.
    let address = unsafe {
        GetProcAddress(
            module,
            c"RtlValidRelativeSecurityDescriptor".as_ptr().cast(),
        )
    }
    .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: the named ntdll export uses the documented BOOLEAN/system ABI:
    // (PSECURITY_DESCRIPTOR, ULONG length, SECURITY_INFORMATION). No kernel import is linked.
    let validate: unsafe extern "system" fn(*const c_void, u32, u32) -> u8 =
        unsafe { std::mem::transmute(address) };
    // SAFETY: the header was checked before any native read; the owned u32 buffer
    // is aligned, holds len initialized bytes, and this API bounds all offsets by len.
    if unsafe { validate(aligned.as_ptr().cast(), len, FILE_SECURITY) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid bounded security descriptor",
        ));
    }
    Ok(aligned)
}

pub(super) fn read_security_descriptor(path: &Path) -> io::Result<Vec<u8>> {
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if wide[..wide.len() - 1].contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in file path",
        ));
    }
    let mut needed = 0;
    // SAFETY: terminated path, a null zero-capacity buffer, and a live length output.
    unsafe {
        GetFileSecurityW(
            wide.as_ptr(),
            FILE_SECURITY,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let capacity = needed;
    let mut words = vec![0u32; (capacity as usize).div_ceil(4)];
    // SAFETY: aligned output storage is at least capacity bytes and lives through the call.
    if unsafe {
        GetFileSecurityW(
            wide.as_ptr(),
            FILE_SECURITY,
            words.as_mut_ptr().cast(),
            capacity,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if needed > capacity {
        return Err(io::Error::other("Security descriptor grew during capture"));
    }
    let bytes: Vec<u8> = words
        .into_iter()
        .flat_map(u32::to_ne_bytes)
        .take(needed as usize)
        .collect();
    validated_descriptor(&bytes)?;
    Ok(bytes)
}

pub(super) fn write_security_descriptor(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut descriptor = validated_descriptor(bytes)?;
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if wide[..wide.len() - 1].contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in file path",
        ));
    }
    // SAFETY: the owned aligned descriptor passed length-bounded native validation;
    // it and the terminated path stay alive throughout this read-only descriptor use.
    if unsafe { SetFileSecurityW(wide.as_ptr(), FILE_SECURITY, descriptor.as_mut_ptr().cast()) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_and_truncated_descriptors_are_rejected_before_application() {
        let mut valid = vec![0; 40];
        valid[0] = 1;
        valid[2] = 4;
        valid[3] = 0x80;
        valid[4] = 28;
        valid[16] = 20;
        valid[20] = 2;
        valid[22] = 8;
        valid[28] = 1;
        valid[29] = 1;
        valid[35] = 5;
        valid[36] = 18;
        validated_descriptor(&valid).unwrap();
        let mut null_dacl = valid.clone();
        null_dacl[16..20].fill(0);
        validated_descriptor(&null_dacl).unwrap();
        for len in 0..valid.len() {
            assert!(
                validated_descriptor(&valid[..len]).is_err(),
                "truncated at {len}"
            );
        }
        for (start, data) in [
            (0, vec![2]),
            (3, vec![0]),
            (4, vec![0; 4]),
            (4, vec![255; 4]),
            (16, vec![255; 4]),
            (22, vec![255; 2]),
            (24, vec![1]),
            (28, vec![2]),
            (29, vec![255]),
        ] {
            let mut malformed = valid.clone();
            malformed[start..start + data.len()].copy_from_slice(&data);
            assert!(
                validated_descriptor(&malformed).is_err(),
                "malformed at {start}"
            );
        }
    }
}
