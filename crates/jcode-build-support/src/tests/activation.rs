// Purpose: Verify immutable local rebuilds, session rollback and shared server tracking decisions.
// Invariants: Preserve prior payload bytes, reject invalid promotions and keep explicit pins across stable updates.
// Outbound module/file tree:
// crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/platform_support.rs
// ├── crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/source_state.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: chrono [test]
// ├── external: sha2 [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use chrono::Utc;

#[cfg(unix)]
#[test]
fn local_profiles_at_one_revision_reuse_only_identical_payloads() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::MetadataExt;

    with_temp_jcode_home(|| {
        let _install = jcode_env::EnvVarGuard::remove("JCODE_INSTALL_DIR");
        let _skip = jcode_env::EnvVarGuard::remove(SKIP_AUTH_GATE_ENV);
        let repo = tempfile::tempdir().unwrap();
        let scripts = repo.path().join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        std::fs::write(scripts.join("check_auth_regressions.sh"), "exit 0\n").unwrap();
        let source = source_state_fixture("abc1234", "123456789abcffff");
        let publish = |binary: PathBuf, profile: &str| {
            std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
            let bytes = format!(
                "#!/bin/sh\n# {profile}\necho '{{\"version\":\"dev\",\"git_hash\":\"abc1234\"}}'\n"
            );
            std::fs::write(&binary, &bytes).unwrap();
            platform_support::set_permissions_executable(&binary).unwrap();
            write_dev_binary_source_metadata(&binary, &source).unwrap();
            let build = publish_local_current_build_for_source(repo.path(), &source).unwrap();
            assert_eq!(
                build.version,
                format!("{}-{:x}", source.version_label, Sha256::digest(&bytes))
            );
            assert_eq!(read_current_version().unwrap(), Some(build.version.clone()));
            assert_eq!(
                std::fs::read_to_string(&build.versioned_path).unwrap(),
                bytes
            );
            std::fs::remove_file(binary).unwrap();
            build
        };
        let first = publish(selfdev_binary_path(repo.path()), "selfdev");
        let inode = std::fs::metadata(&first.versioned_path).unwrap().ino();
        let same = publish(selfdev_binary_path(repo.path()), "selfdev");
        assert_eq!(same.versioned_path, first.versioned_path);
        assert_eq!(
            std::fs::metadata(&same.versioned_path).unwrap().ino(),
            inode
        );
        let next = publish(release_binary_path(repo.path()), "release");
        assert_ne!(first.version, next.version);
        assert_eq!(next.previous_current_version.as_ref(), Some(&first.version));
        assert_eq!(
            std::fs::metadata(&first.versioned_path).unwrap().ino(),
            inode
        );
        assert!(!stable_version_file().unwrap().exists());
    });
}

#[cfg(unix)]
#[test]
fn local_release_rebuild_preserves_previous_payload_and_moves_all_channels() {
    with_temp_jcode_home(|| {
        let _install = jcode_env::EnvVarGuard::remove("JCODE_INSTALL_DIR");
        let _skip = jcode_env::EnvVarGuard::remove(SKIP_AUTH_GATE_ENV);
        let repo = create_git_repo_fixture();
        let repo = repo.path();
        std::fs::create_dir_all(repo.join(".git/info")).unwrap();
        std::fs::write(repo.join(".git/info/exclude"), "/target/\n/scripts/\n").unwrap();
        std::fs::create_dir(repo.join("scripts")).unwrap();
        std::fs::write(repo.join("scripts/check_auth_regressions.sh"), "exit 0\n").unwrap();
        let binary = release_binary_path(repo);
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        let label = current_git_hash(repo).unwrap();
        let install = |bytes: &[u8]| {
            std::fs::write(&binary, bytes).unwrap();
            let installed = install_local_release(repo).unwrap();
            let version = local_binary_version(&binary, &label).unwrap();
            assert_eq!(installed, version_binary_path(&version).unwrap());
            for marker in [
                read_stable_version(),
                read_current_version(),
                read_shared_server_version(),
            ] {
                assert_eq!(marker.unwrap().as_ref(), Some(&version));
            }
            assert_eq!(
                std::fs::read(launcher_binary_path().unwrap()).unwrap(),
                bytes
            );
            installed
        };
        let first = install(b"first");
        assert_eq!(first, install(b"first"));
        assert_ne!(first, install(b"second"));
        assert_eq!(std::fs::read(first).unwrap(), b"first");
    });
}

#[test]
fn pending_activation_can_complete_and_roll_back() {
    with_temp_jcode_home(|| {
        let current_version = "stable-prev";
        let shared_version = "shared-prev";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), current_version)
            .expect("install previous version");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), shared_version)
            .expect("install previous shared version");
        update_current_symlink(current_version).expect("publish previous current");
        update_shared_server_symlink(shared_version).expect("publish previous shared");

        let mut manifest = BuildManifest::default();
        manifest
            .set_pending_activation(PendingActivation {
                session_id: "session-a".to_string(),
                new_version: "canary-next".to_string(),
                previous_current_version: Some(current_version.to_string()),
                previous_shared_server_version: Some(shared_version.to_string()),
                source_fingerprint: Some("fingerprint-a".to_string()),
                requested_at: Utc::now(),
            })
            .expect("set pending activation");

        let completed = complete_pending_activation_for_session("session-a")
            .expect("complete activation")
            .expect("completed version");
        assert_eq!(completed, "canary-next");
        assert_eq!(
            complete_pending_activation_for_session("session-a").unwrap(),
            None
        );
        let manifest = BuildManifest::load().expect("load manifest");
        assert!(manifest.pending_activation.is_none());
        assert_eq!(manifest.canary.as_deref(), Some("canary-next"));
        assert_eq!(manifest.canary_status, Some(CanaryStatus::Passed));

        let mut manifest = BuildManifest::load().expect("reload manifest");
        manifest
            .set_pending_activation(PendingActivation {
                session_id: "session-b".to_string(),
                new_version: "canary-bad".to_string(),
                previous_current_version: Some(current_version.to_string()),
                previous_shared_server_version: Some(shared_version.to_string()),
                source_fingerprint: Some("fingerprint-b".to_string()),
                requested_at: Utc::now(),
            })
            .expect("set second pending activation");

        let rolled_back = rollback_pending_activation_for_session("session-b")
            .expect("rollback activation")
            .expect("rolled back version");
        assert_eq!(rolled_back, "canary-bad");
        assert_eq!(
            rollback_pending_activation_for_session("session-b").unwrap(),
            None
        );
        let restored = read_current_version()
            .expect("read current version")
            .expect("restored current version");
        assert_eq!(restored, current_version);
        let restored_shared = read_shared_server_version()
            .expect("read shared server version")
            .expect("restored shared server version");
        assert_eq!(restored_shared, shared_version);
    });
}

#[test]
fn explicit_promotion_pins_installed_version_without_moving_client_channels() {
    with_temp_jcode_home(|| {
        let stable = "0.22.0";
        let current = "abc1234-dirty-deadbeef";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), stable)
            .expect("install stable");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), current)
            .expect("install current");
        update_stable_symlink(stable).expect("publish stable");
        update_current_symlink(current).expect("publish current");
        update_shared_server_symlink(stable).expect("shared server initially tracks stable");

        let previous = promote_version_to_shared_server(current).expect("promote current");

        assert_eq!(previous.as_deref(), Some(stable));
        assert_eq!(
            read_shared_server_version().unwrap().as_deref(),
            Some(current)
        );
        assert_eq!(read_current_version().unwrap().as_deref(), Some(current));
        assert_eq!(read_stable_version().unwrap().as_deref(), Some(stable));
        assert!(!shared_server_tracks_stable().expect("explicit promotion should pin the channel"));

        let previous = promote_version_to_shared_server(current).expect("repeat promotion");
        assert_eq!(
            previous.as_deref(),
            Some(current),
            "repeating the same promotion is idempotent"
        );
    });
}

#[test]
fn explicit_promotion_rejects_missing_and_path_like_versions() {
    with_temp_jcode_home(|| {
        let missing = promote_version_to_shared_server("not-installed")
            .expect_err("missing version must be rejected");
        assert!(missing.to_string().contains("Version binary not found"));

        for invalid in ["", "..", "../stable", r"..\stable", "C:\\stable"] {
            let error = promote_version_to_shared_server(invalid)
                .expect_err("path-like version must be rejected");
            assert!(
                error
                    .to_string()
                    .contains("Invalid installed version label"),
                "unexpected error for {invalid:?}: {error:#}"
            );
        }
    });
}

#[test]
fn shared_server_candidate_prefers_approved_channel_over_current() {
    with_temp_jcode_home(|| {
        let approved_version = "shared-ok";
        let current_version = "current-dev";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), approved_version)
            .expect("install approved version");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), current_version)
            .expect("install current version");
        update_shared_server_symlink(approved_version).expect("update shared server");
        update_current_symlink(current_version).expect("update current");

        let candidate =
            shared_server_update_candidate(true).expect("expected shared-server candidate");
        assert_eq!(candidate.1, "shared-server");
        let selected = std::fs::canonicalize(candidate.0).expect("canonical selected");
        let approved = std::fs::canonicalize(version_binary_path(approved_version).unwrap())
            .expect("canonical approved");
        assert_eq!(selected, approved);
    });
}

#[test]
fn normal_shared_server_candidate_repairs_stale_shared_channel_to_stable() {
    with_temp_jcode_home(|| {
        let stale_version = "0.14.2";
        let installed_version = "0.17.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), stale_version)
            .expect("install stale shared version");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), installed_version)
            .expect("install installed version");
        update_shared_server_symlink(stale_version).expect("update shared server");
        update_stable_symlink(installed_version).expect("update stable");
        update_current_symlink(installed_version).expect("update current");

        let candidate =
            shared_server_update_candidate(false).expect("expected stable shared-server candidate");
        assert_eq!(candidate.1, "stable");
        let selected = std::fs::canonicalize(candidate.0).expect("canonical selected");
        let installed = std::fs::canonicalize(version_binary_path(installed_version).unwrap())
            .expect("canonical installed");
        assert_eq!(selected, installed);
    });
}

#[test]
fn normal_shared_server_candidate_allows_shared_channel_matching_stable() {
    with_temp_jcode_home(|| {
        let installed_version = "0.17.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), installed_version)
            .expect("install installed version");
        update_shared_server_symlink(installed_version).expect("update shared server");
        update_stable_symlink(installed_version).expect("update stable");

        let candidate = shared_server_update_candidate(false)
            .expect("expected matching shared-server candidate");
        assert_eq!(candidate.1, "shared-server");
    });
}

#[test]
fn normal_shared_server_candidate_ignores_shared_channel_with_missing_marker() {
    with_temp_jcode_home(|| {
        let shared_version = "0.14.2";
        let installed_version = "0.17.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), shared_version)
            .expect("install shared version");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), installed_version)
            .expect("install installed version");
        update_shared_server_symlink(shared_version).expect("update shared server");
        std::fs::remove_file(shared_server_version_file().unwrap()).expect("remove marker");
        update_stable_symlink(installed_version).expect("update stable");

        let candidate = shared_server_update_candidate(false)
            .expect("expected stable candidate when shared marker is missing");
        assert_eq!(candidate.1, "stable");
    });
}

#[test]
fn normal_shared_server_candidate_ignores_shared_channel_with_corrupt_marker() {
    with_temp_jcode_home(|| {
        let shared_version = "0.14.2";
        let installed_version = "0.17.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), shared_version)
            .expect("install shared version");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), installed_version)
            .expect("install installed version");
        update_shared_server_symlink(shared_version).expect("update shared server");
        std::fs::write(
            shared_server_version_file().unwrap(),
            "not-the-installed-version",
        )
        .expect("write corrupt marker");
        update_stable_symlink(installed_version).expect("update stable");

        let candidate = shared_server_update_candidate(false)
            .expect("expected stable candidate when shared marker is corrupt");
        assert_eq!(candidate.1, "stable");
    });
}

#[test]
fn version_match_detects_installed_channel_by_semver_or_git_hash() {
    with_temp_jcode_home(|| {
        std::fs::create_dir_all(builds_dir().unwrap()).expect("create builds dir");
        std::fs::write(stable_version_file().unwrap(), "0.17.0").expect("write stable marker");
        assert!(version_matches_installed_channel(
            "v0.17.0 (abc1234)",
            "different"
        ));
        assert!(!version_matches_installed_channel("v0.14.2", "different"));

        std::fs::write(stable_version_file().unwrap(), "abc1234-dirty-build")
            .expect("write git marker");
        assert!(version_matches_installed_channel(
            "v0.14.2-dev (abc1234)",
            "abc1234"
        ));
    });
}

#[test]
fn shared_server_tracks_stable_when_marker_missing() {
    with_temp_jcode_home(|| {
        std::fs::create_dir_all(builds_dir().unwrap()).expect("create builds dir");
        // No shared-server marker at all: nothing deliberate to protect.
        assert!(shared_server_tracks_stable().expect("tracks stable"));
    });
}

#[test]
fn shared_server_tracks_stable_when_equal_to_stable() {
    with_temp_jcode_home(|| {
        std::fs::create_dir_all(builds_dir().unwrap()).expect("create builds dir");
        std::fs::write(stable_version_file().unwrap(), "0.17.0").expect("write stable");
        std::fs::write(shared_server_version_file().unwrap(), "0.17.0").expect("write shared");
        assert!(shared_server_tracks_stable().expect("tracks stable"));
    });
}

#[test]
fn shared_server_does_not_track_stable_when_pinned_to_selfdev() {
    with_temp_jcode_home(|| {
        std::fs::create_dir_all(builds_dir().unwrap()).expect("create builds dir");
        std::fs::write(stable_version_file().unwrap(), "0.17.0").expect("write stable");
        std::fs::write(
            shared_server_version_file().unwrap(),
            "56f43c3d-dirty-deadbeef",
        )
        .expect("write shared");
        assert!(!shared_server_tracks_stable().expect("does not track stable"));
    });
}

#[test]
fn advance_shared_server_carries_forward_when_tracking_stable() {
    with_temp_jcode_home(|| {
        let old = "0.17.0";
        let new = "0.18.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), old)
            .expect("install old");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), new)
            .expect("install new");
        update_stable_symlink(old).expect("stable old");
        update_shared_server_symlink(old).expect("shared old");

        let advanced = advance_shared_server_if_tracking_stable(new).expect("advance");
        assert!(advanced);
        assert_eq!(
            read_shared_server_version().unwrap().as_deref(),
            Some(new),
            "shared-server should follow the update"
        );
    });
}

#[test]
fn advance_shared_server_preserves_pinned_selfdev_build() {
    with_temp_jcode_home(|| {
        let stable_old = "0.17.0";
        let selfdev = "56f43c3d-dirty-deadbeef";
        let update = "0.18.0";
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), stable_old)
            .expect("install stable");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), selfdev)
            .expect("install selfdev");
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), update)
            .expect("install update");
        update_stable_symlink(stable_old).expect("stable");
        update_shared_server_symlink(selfdev).expect("shared selfdev");

        let advanced = advance_shared_server_if_tracking_stable(update).expect("advance");
        assert!(!advanced, "must not advance a deliberately-promoted build");
        assert_eq!(
            read_shared_server_version().unwrap().as_deref(),
            Some(selfdev),
            "self-dev shared-server build must be preserved across update"
        );
    });
}
