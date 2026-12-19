// Purpose: Check macOS and Linux metadata preservation, default ACL inheritance and external xattr conflicts.
// Invariants: Preserve group and access metadata or leave the original intact when it cannot be restored.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_tests/attributes.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/attributes.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: libc [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[cfg(target_os = "macos")]
fn set_macos_test_xattr(path: &Path, name: &str, value: &[u8]) {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = std::ffi::CString::new(name).unwrap();
    assert_eq!(
        // SAFETY: both CStrings are NUL-terminated and outlive the call, and the
        // kernel reads exactly `value.len()` bytes from the live `value` slice.
        unsafe {
            libc::setxattr(
                path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
}

#[cfg(target_os = "macos")]
fn get_macos_test_xattr(path: &Path, name: &str) -> Vec<u8> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = std::ffi::CString::new(name).unwrap();
    let mut value = vec![0u8; 256];
    // SAFETY: both CStrings are NUL-terminated and outlive the call, and `value`
    // is writable for the `value.len()` bytes the kernel may fill.
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    assert!(size >= 0, "{}", std::io::Error::last_os_error());
    value.truncate(size as usize);
    value
}

#[cfg(target_os = "macos")]
#[test]
fn macos_generated_provenance_does_not_block_new_file_rewind() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("new-metadata");
    let first = checkpoint("macos-new-metadata", 0, "create").unwrap();
    mutate("macos-new-metadata", &path, Some(b"created")).unwrap();
    let dir = directory("macos-new-metadata").unwrap();
    let history = load(&dir).unwrap();
    let actual = state(&dir, &path).unwrap();
    assert!(history.expected[&path].matches(&actual));
    assert!(
        !actual
            .metadata
            .unwrap()
            .xattrs
            .contains_key("com.apple.provenance")
    );
    assert!(history.checkpoints[0].blocked.is_empty());
    let second = checkpoint("macos-new-metadata", 1, "edit").unwrap();
    mutate("macos-new-metadata", &path, Some(b"edited")).unwrap();
    mutate("macos-new-metadata", &path, None).unwrap();
    assert_eq!(restore("macos-new-metadata", &second.id).unwrap(), 1);
    assert_eq!(restore("macos-new-metadata", &second.id).unwrap(), 0);
    assert_eq!(restore("macos-new-metadata", &first.id).unwrap(), 1);
    assert!(!path.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_edit_and_rewind_preserve_xattrs_and_detect_external_conflicts() {
    use std::os::unix::fs::MetadataExt;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path())
        .unwrap()
        .join("macos-metadata");
    fs::write(&path, b"before").unwrap();
    let original = fs::metadata(&path).unwrap();
    // macOS names need no Linux user. prefix; also cover binary and empty values.
    let attrs = [
        ("com.jcode.binary", &b"\0\xffpreserved"[..]),
        ("com.jcode.empty", &b""[..]),
    ];
    for (name, value) in attrs {
        set_macos_test_xattr(&path, name, value);
    }
    let cp = checkpoint("macos-metadata", 0, "edit").unwrap();
    mutate("macos-metadata", &path, Some(b"after")).unwrap();
    for (name, value) in attrs {
        assert_eq!(get_macos_test_xattr(&path, name), value);
    }
    assert_eq!(restore("macos-metadata", &cp.id).unwrap(), 1);
    assert_eq!(fs::read(&path).unwrap(), b"before");
    for (name, value) in attrs {
        assert_eq!(get_macos_test_xattr(&path, name), value);
    }
    let restored = fs::metadata(&path).unwrap();
    assert_eq!(
        (restored.uid(), restored.gid()),
        (original.uid(), original.gid())
    );
    mutate("macos-metadata", &path, Some(b"tracked edit")).unwrap();
    set_macos_test_xattr(&path, "com.jcode.binary", b"external");
    assert!(!checkpoints("macos-metadata").unwrap()[0].can_restore_files);
    assert!(restore("macos-metadata", &cp.id).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"tracked edit");
    assert_eq!(get_macos_test_xattr(&path, "com.jcode.binary"), b"external");
}

#[cfg(target_os = "linux")]
#[test]
fn checkpointed_new_files_match_ordinary_creation_mode_group_and_default_acl() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let dir = fs::canonicalize(work.path()).unwrap().join("inherit");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o2770)).unwrap();
    // Default ACL: owner rw, another user r, everyone else nothing.
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, permissions, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, jcode_sys::geteuid().wrapping_add(1)),
        (4, 0, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    write_xattrs(
        &dir,
        &BTreeMap::from([("system.posix_acl_default".into(), acl)]),
    )
    .unwrap();
    let ordinary = dir.join("ordinary");
    fs::write(&ordinary, b"created").unwrap();
    let tracked = dir.join("tracked");
    let cp = checkpoint("new-file-inherit", 0, "create").unwrap();
    mutate("new-file-inherit", &tracked, Some(b"created")).unwrap();

    let (expected, actual) = (
        fs::metadata(&ordinary).unwrap(),
        fs::metadata(&tracked).unwrap(),
    );
    assert_eq!(actual.mode(), expected.mode());
    assert_eq!(actual.mode() & 0o007, 0);
    assert_eq!(
        (actual.uid(), actual.gid()),
        (expected.uid(), expected.gid())
    );
    let inherited = read_xattrs(&ordinary).unwrap();
    assert!(inherited.contains_key("system.posix_acl_access"));
    assert_eq!(read_xattrs(&tracked).unwrap(), inherited);
    assert!(checkpoints("new-file-inherit").unwrap()[0].can_restore_files);
    assert_eq!(restore("new-file-inherit", &cp.id).unwrap(), 1);
    assert!(!tracked.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn unsupported_xattr_errors_are_distinguished_from_other_failures() {
    assert!(xattrs_unsupported(&std::io::Error::from_raw_os_error(
        libc::ENOTSUP
    )));
    assert!(xattrs_unsupported(&std::io::Error::from_raw_os_error(
        libc::EOPNOTSUPP
    )));
    assert!(!xattrs_unsupported(&std::io::Error::from_raw_os_error(
        libc::EACCES
    )));
    assert!(!xattrs_unsupported(&std::io::Error::from_raw_os_error(
        libc::EIO
    )));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_edit_and_rewind_preserve_posix_access_acl() {
    use std::os::unix::fs::PermissionsExt;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("acl");
    fs::write(&path, b"before").unwrap();
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, permissions, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, jcode_sys::geteuid().wrapping_add(1)),
        (4, 0, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    write_xattrs(
        &path,
        &BTreeMap::from([("system.posix_acl_access".into(), acl.clone())]),
    )
    .unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    let cp = checkpoint("acl", 0, "edit").unwrap();
    mutate("acl", &path, Some(b"after")).unwrap();
    assert_eq!(read_xattrs(&path).unwrap()["system.posix_acl_access"], acl);
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode(), mode);
    restore("acl", &cp.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"before");
    assert_eq!(read_xattrs(&path).unwrap()["system.posix_acl_access"], acl);
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode(), mode);
}

#[cfg(target_os = "linux")]
#[test]
fn unwriteable_security_metadata_leaves_the_original_file_untouched() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("security");
    fs::write(&path, b"before").unwrap();
    let dir = directory("security").unwrap();
    let before = state(&dir, &path).unwrap();
    let mut after = before.clone();
    after.blob = Some(store_blob(&dir, b"after").unwrap());
    after
        .metadata
        .as_mut()
        .unwrap()
        .xattrs
        .insert("security.jcode-invalid".into(), vec![1]);
    assert!(
        apply(
            &dir,
            &Change {
                path: path.clone(),
                before,
                after
            },
            false
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"before");
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn tracked_edit_and_rewind_preserve_unprivileged_xattrs_and_group() {
    use std::os::unix::fs::MetadataExt;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("metadata");
    fs::write(&path, b"before").unwrap();
    let group = fs::metadata(&path).unwrap().gid();
    let name = std::ffi::CString::new("user.jcode-test").unwrap();
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let value = b"preserved";
    assert_eq!(
        // SAFETY: both CStrings are NUL-terminated and outlive the call, and the
        // kernel reads exactly `value.len()` bytes from the live `value` slice.
        unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        },
        0
    );
    let checkpoint = checkpoint("metadata", 0, "edit").unwrap();
    mutate("metadata", &path, Some(b"after")).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().gid(), group);
    // A fresh process/session read compares user xattrs as part of the state,
    // and restore materializes the before-image metadata from durable history.
    let durable: History = serde_json::from_slice(
        &fs::read(directory("metadata").unwrap().join("history.json")).unwrap(),
    )
    .unwrap();
    assert!(durable.expected[&path].metadata.is_some());
    let mut restored = [0u8; 32];
    // SAFETY: both CStrings are NUL-terminated and outlive the call, and
    // `restored` is writable for the `restored.len()` bytes the kernel may fill.
    let size = unsafe {
        libc::getxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            restored.as_mut_ptr().cast(),
            restored.len(),
        )
    };
    assert_eq!(&restored[..size as usize], value);
    restore("metadata", &checkpoint.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"before");
    assert_eq!(fs::metadata(&path).unwrap().gid(), group);
    // SAFETY: both CStrings are NUL-terminated and outlive the call, and
    // `restored` is writable for the `restored.len()` bytes the kernel may fill.
    let size = unsafe {
        libc::getxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            restored.as_mut_ptr().cast(),
            restored.len(),
        )
    };
    assert_eq!(&restored[..size as usize], value);
}

#[cfg(target_os = "linux")]
#[test]
fn external_user_xattr_change_blocks_rewind_even_when_bytes_are_unchanged() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("metadata-conflict");
    fs::write(&path, b"same bytes").unwrap();
    let name = std::ffi::CString::new("user.jcode-conflict").unwrap();
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let initial = b"initial";
    assert_eq!(
        // SAFETY: both CStrings are NUL-terminated and outlive the call, and the
        // kernel reads exactly `initial.len()` bytes from the live slice.
        unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                initial.as_ptr().cast(),
                initial.len(),
                0,
            )
        },
        0
    );
    let cp = checkpoint("metadata-conflict", 0, "capture").unwrap();
    mutate("metadata-conflict", &path, Some(b"tracked edit")).unwrap();
    let changed = b"external";
    assert_eq!(
        // SAFETY: both CStrings are NUL-terminated and outlive the call, and the
        // kernel reads exactly `changed.len()` bytes from the live slice.
        unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                changed.as_ptr().cast(),
                changed.len(),
                0,
            )
        },
        0
    );
    assert!(restore("metadata-conflict", &cp.id).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"tracked edit");
    let mut current = [0u8; 32];
    // SAFETY: both CStrings are NUL-terminated and outlive the call, and
    // `current` is writable for the `current.len()` bytes the kernel may fill.
    let size = unsafe {
        libc::getxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            current.as_mut_ptr().cast(),
            current.len(),
        )
    };
    assert_eq!(&current[..size as usize], changed);
}
