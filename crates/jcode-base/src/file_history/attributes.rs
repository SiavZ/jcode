// Purpose: Capture and restore extended attributes and macOS access control lists.
// Invariants: Preserve binary attribute values and propagate unexpected OS failures instead of treating them as empty metadata.
// Outbound module/file tree:
// crates/jcode-base/src/file_history/attributes.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history/attributes.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_acl_tests.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// └── crates/jcode-base/src/file_history_tests/permissions.rs
use super::*;

#[cfg(target_os = "linux")]
pub(super) fn read_xattrs(path: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the path is a valid C string; a null buffer of size 0 only asks for the length.
    let size = unsafe { libc::llistxattr(c_path.as_ptr(), std::ptr::null_mut(), 0) };
    if size < 0 {
        let error = std::io::Error::last_os_error();
        if xattrs_unsupported(&error) {
            return Ok(BTreeMap::new());
        }
        return Err(error).context("Could not list file extended attributes");
    }
    let mut names = vec![0u8; size as usize];
    // SAFETY: the path is a valid C string and the buffer is writable for `names.len()` bytes.
    let got = unsafe { libc::llistxattr(c_path.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    if got < 0 {
        let error = std::io::Error::last_os_error();
        if xattrs_unsupported(&error) {
            return Ok(BTreeMap::new());
        }
        return Err(error).context("Could not read file extended attribute names");
    }
    ensure!(
        got as usize <= names.len(),
        "File extended attributes changed during capture"
    );
    names.truncate(got as usize);
    let mut attrs = BTreeMap::new();
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name_c = std::ffi::CString::new(name)?;
        let size =
            // SAFETY: both names are valid C strings; a null buffer of size 0 only asks for the length.
            unsafe { libc::lgetxattr(c_path.as_ptr(), name_c.as_ptr(), std::ptr::null_mut(), 0) };
        ensure!(size >= 0, "Could not read extended attribute size");
        let mut value = vec![0u8; size as usize];
        // SAFETY: both names are valid C strings and the buffer is writable for `value.len()` bytes.
        let got = unsafe {
            libc::lgetxattr(
                c_path.as_ptr(),
                name_c.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            )
        };
        ensure!(got >= 0, "Could not read extended attribute");
        ensure!(
            got as usize <= value.len(),
            "File extended attribute changed during capture"
        );
        value.truncate(got as usize);
        attrs.insert(String::from_utf8(name.to_vec())?, value);
    }
    Ok(attrs)
}

#[cfg(target_os = "linux")]
pub(super) fn xattrs_unsupported(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::ENOTSUP)
}

#[cfg(target_os = "macos")]
pub(super) fn read_xattrs(path: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: c_path is NUL-terminated; a null zero-length buffer only queries size.
    let size = unsafe {
        libc::listxattr(
            c_path.as_ptr(),
            std::ptr::null_mut(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if size < 0 {
        return Err(std::io::Error::last_os_error())
            .context("Could not list file extended attributes");
    }
    let mut names = vec![0u8; size as usize];
    // SAFETY: names is writable for exactly names.len() bytes; c_path stays live.
    let got = unsafe {
        libc::listxattr(
            c_path.as_ptr(),
            names.as_mut_ptr().cast(),
            names.len(),
            libc::XATTR_NOFOLLOW,
        )
    };
    if got < 0 {
        return Err(std::io::Error::last_os_error())
            .context("Could not read file extended attribute names");
    }
    // A zero-sized call only queries the size. Refuse a concurrently grown list.
    ensure!(
        got as usize <= names.len(),
        "File extended attributes changed during capture"
    );
    names.truncate(got as usize);
    let mut attrs = BTreeMap::new();
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        // macOS generates provenance on new inodes, including our staging
        // files. It is platform bookkeeping, not restorable user metadata.
        if name == b"com.apple.provenance" {
            continue;
        }
        let name_c = std::ffi::CString::new(name)?;
        // SAFETY: both names are NUL-terminated; a null zero-length buffer queries size.
        let size = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                name_c.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if size < 0 {
            return Err(std::io::Error::last_os_error())
                .context("Could not read extended attribute size");
        }
        let mut value = vec![0u8; size as usize];
        // SAFETY: value is writable for its passed length; both C strings stay live.
        let got = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                name_c.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if got < 0 {
            return Err(std::io::Error::last_os_error())
                .context("Could not read extended attribute");
        }
        ensure!(
            got as usize <= value.len(),
            "File extended attribute changed during capture"
        );
        value.truncate(got as usize);
        attrs.insert(String::from_utf8(name.to_vec())?, value);
    }
    Ok(attrs)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub(super) fn read_xattrs(_path: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    Ok(BTreeMap::new())
}

#[cfg(target_os = "linux")]
pub(super) fn write_xattrs(path: &Path, attrs: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // A staged inode can inherit a parent ACL or security label of its own.
    for name in read_xattrs(path)?
        .keys()
        .filter(|name| !attrs.contains_key(*name))
    {
        let name = std::ffi::CString::new(name.as_bytes())?;
        // SAFETY: the path and the name are valid C strings.
        if unsafe { libc::lremovexattr(c_path.as_ptr(), name.as_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error())
                .context("Could not remove inherited extended attribute");
        }
    }
    for (name, value) in attrs {
        let name = std::ffi::CString::new(name.as_bytes())?;
        // SAFETY: the path and the name are valid C strings and `value` is readable for `value.len()` bytes.
        let result = unsafe {
            libc::lsetxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            return Err(error).context("Could not restore extended attribute");
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn write_xattrs(path: &Path, attrs: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    for (name, value) in attrs
        .iter()
        .filter(|(name, _)| name.as_str() != "com.apple.provenance")
    {
        let name = std::ffi::CString::new(name.as_bytes())?;
        // SAFETY: both C strings and all value.len() readable bytes outlive this call.
        let result = unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error())
                .context("Could not restore extended attribute");
        }
    }
    Ok(())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub(super) fn write_xattrs(_path: &Path, _attrs: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    Ok(())
}

// macOS ACL access via acl(3). `libc` does not expose these, so declare them.
#[cfg(target_os = "macos")]
const ACL_TYPE_EXTENDED: u32 = 0x0000_0100;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn acl_get_file(path: *const libc::c_char, acl_type: u32) -> *mut libc::c_void;
    fn acl_set_file(
        path: *const libc::c_char,
        acl_type: u32,
        acl: *mut libc::c_void,
    ) -> libc::c_int;
    fn acl_to_text(acl: *mut libc::c_void, len: *mut isize) -> *mut libc::c_char;
    fn acl_from_text(text: *const libc::c_char) -> *mut libc::c_void;
    fn acl_init(count: libc::c_int) -> *mut libc::c_void;
    fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
}

/// Read a macOS extended ACL as its text form. Empty means no extended ACL
/// (the common case: `acl_get_file` returns null). Best effort, like xattrs.
#[cfg(target_os = "macos")]
pub(super) fn read_acl(path: &Path) -> Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: c_path is NUL-terminated and live; the returned ACL is owned until acl_free.
    let acl = unsafe { acl_get_file(c_path.as_ptr(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return Ok(Vec::new());
    }
    let mut len: isize = 0;
    // SAFETY: acl is a live non-null ACL and len points to writable length storage.
    let text = unsafe { acl_to_text(acl, &mut len) };
    let result = if text.is_null() {
        Err(std::io::Error::last_os_error()).context("Could not serialize ACL")
    } else {
        // SAFETY: acl_to_text returned non-null storage valid for its reported byte count.
        let bytes =
            unsafe { std::slice::from_raw_parts(text.cast::<u8>(), len.max(0) as usize) }.to_vec();
        // SAFETY: text is the allocation from acl_to_text, copied above and never reused.
        unsafe { acl_free(text.cast::<libc::c_void>()) };
        Ok(bytes)
    };
    // SAFETY: this is the owned ACL from the successful constructor, freed exactly once.
    unsafe { acl_free(acl) };
    result
}

/// Restore a captured macOS ACL onto the staged file before it replaces the
/// original. An empty capture means the original had none, so clear any ACL
/// the sibling inherited rather than let the replacement widen access.
#[cfg(target_os = "macos")]
pub(super) fn write_acl(path: &Path, acl_text: &[u8]) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    if acl_text.is_empty() {
        // SAFETY: acl_init takes an integer count and returns owned ACL storage.
        let empty = unsafe { acl_init(0) };
        if empty.is_null() {
            return Err(std::io::Error::last_os_error()).context("Could not build empty ACL");
        }
        // SAFETY: the C path and non-null empty ACL remain live through the call.
        let rc = unsafe { acl_set_file(c_path.as_ptr(), ACL_TYPE_EXTENDED, empty) };
        // SAFETY: empty is the owned acl_init result and is not accessed again.
        unsafe { acl_free(empty) };
        // Clearing an ACL that is already absent reports ENOENT; that is fine.
        if rc != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ENOENT) {
                return Err(error).context("Could not clear inherited ACL");
            }
        }
        return Ok(());
    }
    let c_text = std::ffi::CString::new(acl_text)?;
    // SAFETY: c_text is NUL-terminated and live; the parsed ACL is owned until freed.
    let acl = unsafe { acl_from_text(c_text.as_ptr()) };
    if acl.is_null() {
        return Err(std::io::Error::last_os_error()).context("Could not parse stored ACL");
    }
    // SAFETY: the C path and successfully parsed non-null ACL both remain live.
    let rc = unsafe { acl_set_file(c_path.as_ptr(), ACL_TYPE_EXTENDED, acl) };
    // SAFETY: this is the owned ACL from the successful constructor, freed exactly once.
    unsafe { acl_free(acl) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("Could not restore ACL");
    }
    Ok(())
}
