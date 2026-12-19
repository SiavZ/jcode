// Purpose: Detect symlink and hardlink targets that cannot safely be restored through replacement.
// Invariants: Treat unverifiable link counts as unsafe while preserving ordinary edits through aliases.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: windows_sys [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history.rs
// └── crates/jcode-base/src/file_history/transactions.rs
use super::*;

pub(super) fn aliased_target(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| {
        if metadata.file_type().is_symlink() {
            return true;
        }
        #[cfg(any(unix, windows))]
        if metadata.is_file() {
            return match single_link(path, &metadata) {
                Ok(single) => !single,
                Err(error) => {
                    crate::logging::warn(&format!(
                        "Cannot verify file link count for {}: {error}",
                        path.display()
                    ));
                    true
                }
            };
        }
        false
    })
}

#[cfg(unix)]
pub(super) fn single_link(_: &Path, metadata: &fs::Metadata) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(metadata.nlink() == 1)
}

#[cfg(windows)]
pub(super) fn single_link(path: &Path, _: &fs::Metadata) -> Result<bool> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
    };
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    // SAFETY: the live handle and writable integer-only struct outlive the call.
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        info
    };
    Ok(info.nNumberOfLinks == 1)
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::super::*;

    #[test]
    fn hardlinks_preserve_edit_behavior_but_disable_restore() {
        let _env = crate::storage::lock_test_env();
        let (_home, work) = fixture();
        let cp = checkpoint("hardlinks", 0, "prompt").unwrap();
        let real = work.path().join("real");
        let alias = work.path().join("alias");
        fs::write(&real, b"before").unwrap();
        fs::hard_link(&real, &alias).unwrap();
        mutate("hardlinks", &real, Some(b"after")).unwrap();
        assert_eq!(fs::read(&real).unwrap(), b"after");
        assert_eq!(fs::read(&alias).unwrap(), b"after");
        assert!(safe_path(&real).is_err());
        assert!(!checkpoints("hardlinks").unwrap()[0].can_restore_files);
        assert!(restore("hardlinks", &cp.id).is_err());
    }
}
