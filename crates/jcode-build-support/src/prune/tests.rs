// Purpose: Simulate old installations, mapped executables, channel references and rollback backups.
// Invariants: Verify dry runs preserve files and unreadable protection metadata prevents deletion.
// Outbound module/file tree:
// crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: chrono [test]
// ├── external: libc [test]
// └── external: std [test]
use super::*;
use crate::tests::with_temp_jcode_home;
use crate::{update_current_symlink, update_shared_server_symlink, update_stable_symlink};
use std::time::Duration;

fn install(label: &str, age_secs: u64) -> PathBuf {
    let dir = builds_dir().unwrap().join("versions").join(label);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(binary_name());
    std::fs::write(&path, format!("binary {label}")).unwrap();
    // Put the fixture clock ahead of the freshly created directories.
    // Otherwise their mtimes hide the relative ages on coarse filesystems.
    let mtime = SystemTime::now() + Duration::from_secs(86_400) - Duration::from_secs(age_secs);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    path
}

fn remaining() -> Vec<String> {
    let mut labels: Vec<String> = std::fs::read_dir(builds_dir().unwrap().join("versions"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    labels.sort();
    labels
}

#[test]
fn keep_setting_defaults_disables_on_zero_and_ignores_junk() {
    assert_eq!(parse_keep(None), Some(DEFAULT_KEEP_VERSIONS));
    assert_eq!(parse_keep(Some("  ")), Some(DEFAULT_KEEP_VERSIONS));
    assert_eq!(parse_keep(Some("5")), Some(5));
    assert_eq!(parse_keep(Some("0")), None);
    assert_eq!(parse_keep(Some("lots")), Some(DEFAULT_KEEP_VERSIONS));
}

#[test]
fn prune_keeps_recent_and_referenced_versions_and_removes_the_rest() {
    with_temp_jcode_home(|| {
        for (index, label) in ["v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8"]
            .iter()
            .enumerate()
        {
            install(label, 1000 - index as u64 * 100);
        }
        // Channels on old versions: stable via link + marker, shared-server
        // pinned to an older build, current on the newest.
        update_stable_symlink("v2").unwrap();
        update_shared_server_symlink("v1").unwrap();
        update_current_symlink("v8").unwrap();
        let mut manifest = BuildManifest::load().unwrap_or_default();
        manifest.pending_activation = Some(crate::PendingActivation {
            session_id: "s".into(),
            new_version: "v8".into(),
            previous_current_version: Some("v3".into()),
            previous_shared_server_version: None,
            source_fingerprint: None,
            requested_at: chrono::Utc::now(),
        });
        manifest.save().unwrap();

        let dry = prune_versions(2, true, &HashSet::new(), None).unwrap();
        assert_eq!(dry.removed, vec!["v6", "v5", "v4"]);
        assert_eq!(remaining().len(), 8, "a dry run must not delete anything");

        let report = prune_versions(2, false, &HashSet::new(), Some("v5")).unwrap();
        assert_eq!(report.removed, vec!["v6", "v4"]);
        assert!(report.freed_bytes > 0);
        assert_eq!(remaining(), vec!["v1", "v2", "v3", "v5", "v7", "v8"]);
        let why = |label: &str| {
            report
                .kept
                .iter()
                .find(|(kept, _)| kept == label)
                .map(|(_, why)| why.clone())
                .unwrap()
        };
        assert!(why("v8").contains(&"current") && why("v8").contains(&"recent"));
        assert_eq!(why("v7"), vec!["recent"]);
        assert_eq!(why("v5"), vec!["rollback"]);
        assert_eq!(why("v3"), vec!["pending activation"]);
        assert!(why("v2").contains(&"stable"));
        assert!(why("v1").contains(&"shared-server"));
    });
}

#[test]
#[cfg(unix)]
fn prune_keeps_a_version_whose_binary_is_running() {
    with_temp_jcode_home(|| {
        install("old-running", 500);
        install("old-idle", 400);
        let running_binary = install("old-running-link", 300);
        install("new", 10);
        update_current_symlink("new").unwrap();
        // A process that started from `old-running` through any hard link
        // or symlink has that binary's file id.
        let original = builds_dir()
            .unwrap()
            .join("versions/old-running")
            .join(binary_name());
        std::fs::remove_file(&original).unwrap();
        std::fs::hard_link(&running_binary, &original).unwrap();
        let running: HashSet<FileId> = [file_id(&std::fs::metadata(&running_binary).unwrap())]
            .into_iter()
            .flatten()
            .collect();

        let report = prune_versions(0, false, &running, None).unwrap();

        assert_eq!(report.removed, vec!["old-idle"]);
        assert_eq!(remaining(), vec!["new", "old-running", "old-running-link"]);
    });
}

#[test]
#[cfg(target_os = "macos")]
fn missing_process_path_still_protects_the_mapped_executable() {
    let pid = std::process::id() as i32;
    let mut ids = HashSet::new();
    let missing = || Err(std::io::Error::from_raw_os_error(libc::ENOENT));
    record_running_files(pid, missing(), &mut ids).unwrap();
    let exe = std::env::current_exe().unwrap();
    assert!(ids.contains(&path_file_id(&exe).unwrap()));
    assert!(record_running_files(-1, missing(), &mut ids).is_err());
    let denied = Err(std::io::Error::from_raw_os_error(libc::EACCES));
    assert!(record_running_files(pid, denied, &mut ids).is_err());
}

#[test]
fn complete_running_inventory_includes_this_test_process() {
    let ids = running_executable_ids();
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        assert!(ids.is_none(), "unsupported platforms must not prune");
        return;
    }
    // A live process may have an unlinked executable. The production
    // caller must defer pruning when the inventory is incomplete.
    let Some(ids) = ids else { return };
    let exe = std::env::current_exe().unwrap();
    let id = file_id(&std::fs::metadata(exe).unwrap()).unwrap();
    assert!(ids.contains(&id), "own executable missing from running set");
}

#[test]
fn prune_without_a_versions_dir_is_a_no_op() {
    with_temp_jcode_home(|| {
        let report = prune_versions(1, false, &HashSet::new(), None).unwrap();
        assert!(report.removed.is_empty() && report.kept.is_empty());
    });
}

#[test]
#[cfg(unix)]
fn prune_keeps_ghe_backup_targets_until_backup_is_removed() {
    with_temp_jcode_home(|| {
        let direct = install("old-direct", 500);
        let indirect = install("old-launcher", 400);
        install("old-marker", 300);
        install("unreferenced", 200);
        let backup = builds_dir().unwrap().join("ghe-install-backups/fixture");
        std::fs::create_dir_all(&backup).unwrap();
        std::os::unix::fs::symlink(direct, backup.join("0")).unwrap();
        std::fs::write(backup.join("target-4"), indirect.to_str().unwrap()).unwrap();
        std::fs::write(backup.join("3"), "old-marker\n").unwrap();

        let report = prune_versions(0, false, &HashSet::new(), None).unwrap();
        assert_eq!(report.removed, vec!["unreferenced"]);
        assert_eq!(
            remaining(),
            vec!["old-direct", "old-launcher", "old-marker"]
        );
        std::fs::remove_dir_all(backup).unwrap();
        prune_versions(0, false, &HashSet::new(), None).unwrap();
        assert!(remaining().is_empty());
    });
}

#[test]
fn prune_fails_closed_on_unreadable_ghe_backup_metadata() {
    with_temp_jcode_home(|| {
        install("old", 500);
        let backup = builds_dir().unwrap().join("ghe-install-backups/fixture");
        std::fs::create_dir_all(backup.join("target-0")).unwrap();
        assert!(prune_versions(0, false, &HashSet::new(), None).is_err());
        assert_eq!(remaining(), vec!["old"]);
    });
}

#[test]
fn prune_deletes_nothing_when_the_manifest_is_unreadable() {
    with_temp_jcode_home(|| {
        install("old", 500);
        install("new", 10);
        let manifest = crate::manifest_path().unwrap();
        std::fs::write(&manifest, "{ not json").unwrap();
        std::fs::write(manifest.with_extension("bak"), "{}").unwrap();
        assert!(BuildManifest::load().is_ok());
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), "{ not json");

        assert!(prune_versions(0, false, &HashSet::new(), None).is_err());
        assert_eq!(remaining(), vec!["new", "old"]);
    });
}
