// Purpose: Check label validation, payload reuse, failed staging and server channel selection.
// Invariants: Reject nested or changed payloads without replacing the active binary or moving its markers.
// Outbound module/file tree:
// crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/publication/tests/processes.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use crate::tests::with_temp_jcode_home;

#[test]
fn rejects_unsafe_version_labels() {
    for label in [
        "",
        ".",
        "..",
        ".hidden",
        "../escape",
        "a/b",
        "a\\b",
        " a",
        "a:",
        "a\n",
    ] {
        assert!(validate_version(label).is_err(), "{label:?}");
    }
}

#[test]
fn accepts_supported_version_labels() {
    for label in ["0.95.1", "main-abc123", "abc123-dirty-456", "v1.0.0+build"] {
        validate_version(label).unwrap();
    }
}

#[test]
fn stable_publication_advances_current_and_preserves_deliberate_server_pin() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        std::fs::write(payload.path().join(binary_name()), b"release").unwrap();
        let old = builds_dir().unwrap().join("versions/old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(binary_name()), b"old").unwrap();
        crate::update_current_symlink("old").unwrap();
        crate::update_shared_server_symlink("old").unwrap();
        publish_prepared_build(
            payload.path(),
            "new",
            PreparedBuildChannel::Stable,
            &payload.path().join("launcher"),
            false,
        )
        .unwrap();
        assert_eq!(
            crate::read_current_version().unwrap().as_deref(),
            Some("new")
        );
        assert_eq!(
            crate::read_shared_server_version().unwrap().as_deref(),
            Some("old")
        );
    });
}

#[test]
fn stable_publication_advances_missing_tracking_and_public_release_server_channels() {
    for previous_shared in [
        None,
        Some("1.0.0"),
        Some("1.0.0-preview.2"),
        Some("1.0.0+build"),
    ] {
        with_temp_jcode_home(|| {
            let payload = tempfile::tempdir().unwrap();
            std::fs::write(payload.path().join(binary_name()), b"release").unwrap();
            let old = builds_dir().unwrap().join("versions/1.0.0");
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join(binary_name()), b"old").unwrap();
            crate::update_stable_symlink("1.0.0").unwrap();
            if let Some(previous) = previous_shared {
                let shared = builds_dir().unwrap().join("versions").join(previous);
                std::fs::create_dir_all(&shared).unwrap();
                std::fs::write(shared.join(binary_name()), b"old").unwrap();
                crate::update_shared_server_symlink(previous).unwrap();
            }
            publish_prepared_build(
                payload.path(),
                "1.1.0",
                PreparedBuildChannel::Stable,
                &payload.path().join("launcher"),
                false,
            )
            .unwrap();
            assert_eq!(
                crate::read_shared_server_version().unwrap().as_deref(),
                Some("1.1.0"),
                "previous shared-server marker {previous_shared:?}"
            );
        });
    }
}

#[test]
fn publication_preserves_wrapper_payload_and_libraries() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            (binary_name(), "wrapper"),
            ("jcode-linux.bin", "payload"),
            ("libssl.so.3", "library"),
        ] {
            std::fs::write(payload.path().join(name), bytes).unwrap();
        }
        let result = publish_prepared_build(
            payload.path(),
            "new",
            PreparedBuildChannel::Current,
            &payload.path().join("launcher"),
            false,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(result.parent().unwrap().join("libssl.so.3")).unwrap(),
            "library"
        );
        assert_eq!(
            std::fs::read_to_string(result.parent().unwrap().join("jcode-linux.bin")).unwrap(),
            "payload"
        );
        assert_eq!(
            result.metadata().unwrap().modified().unwrap(),
            result
                .parent()
                .unwrap()
                .join("jcode-linux.bin")
                .metadata()
                .unwrap()
                .modified()
                .unwrap()
        );
    });
}

#[test]
fn missing_binary_fails_before_creating_version() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        assert!(
            publish_prepared_build(
                payload.path(),
                "new",
                PreparedBuildChannel::Stable,
                &payload.path().join("launcher"),
                false
            )
            .is_err()
        );
        assert!(!builds_dir().unwrap().join("versions/new").exists());
    });
}

#[test]
fn directories_in_prepared_payload_fail_before_creating_version() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        std::fs::write(payload.path().join(binary_name()), b"bin").unwrap();
        std::fs::create_dir(payload.path().join("unexpected")).unwrap();
        assert!(
            publish_prepared_build(
                payload.path(),
                "new",
                PreparedBuildChannel::Stable,
                &payload.path().join("launcher"),
                false
            )
            .is_err()
        );
        assert!(!builds_dir().unwrap().join("versions/new").exists());
    });
}

#[cfg(unix)]
#[test]
fn single_binary_reinstall_and_failed_staging_preserve_the_active_build() {
    with_temp_jcode_home(|| {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join(binary_name());
        std::fs::write(&source, b"#!/bin/sh\necho old\n").unwrap();
        let installed = crate::install_binary_at_version(&source, "rev").unwrap();
        crate::update_current_symlink("rev").unwrap();
        assert_eq!(
            crate::install_binary_at_version(&source, "rev").unwrap(),
            installed
        );
        std::fs::write(&source, b"#!/bin/sh\necho new\n").unwrap();
        assert!(crate::install_binary_at_version(&source, "rev").is_err());
        assert!(crate::install_binary_at_version(&source, "../escape").is_err());

        let versions = builds_dir().unwrap().join("versions");
        let files = vec![
            (binary_name().into(), source),
            ("payload.bin".into(), scratch.path().join("missing")),
        ];
        assert!(install_files(&versions, "incomplete", files).is_err());
        assert_eq!(std::fs::read_dir(versions).unwrap().count(), 1);
        let output = std::process::Command::new(crate::current_binary_path().unwrap())
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"old\n");
    });
}

#[test]
fn identical_republication_reuses_immutable_payload() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        let launcher = tempfile::tempdir().unwrap();
        std::fs::write(payload.path().join(binary_name()), b"release").unwrap();
        let installed = publish_prepared_build(
            payload.path(),
            "new",
            PreparedBuildChannel::Stable,
            &launcher.path().join(binary_name()),
            false,
        )
        .unwrap();
        let before = std::fs::metadata(&installed).unwrap().modified().unwrap();
        publish_prepared_build(
            payload.path(),
            "new",
            PreparedBuildChannel::Stable,
            &launcher.path().join(binary_name()),
            false,
        )
        .unwrap();
        assert_eq!(
            std::fs::metadata(installed).unwrap().modified().unwrap(),
            before
        );
    });
}

#[test]
fn differing_republication_preserves_existing_payload_and_channels() {
    with_temp_jcode_home(|| {
        let payload = tempfile::tempdir().unwrap();
        let launcher = tempfile::tempdir().unwrap();
        std::fs::write(payload.path().join(binary_name()), b"release").unwrap();
        let installed = publish_prepared_build(
            payload.path(),
            "old",
            PreparedBuildChannel::Current,
            &launcher.path().join(binary_name()),
            false,
        )
        .unwrap();
        std::fs::write(payload.path().join(binary_name()), b"replacement").unwrap();
        assert!(
            publish_prepared_build(
                payload.path(),
                "old",
                PreparedBuildChannel::Current,
                &launcher.path().join(binary_name()),
                false
            )
            .is_err()
        );
        assert_eq!(std::fs::read(installed).unwrap(), b"release");
        assert_eq!(
            crate::read_current_version().unwrap().as_deref(),
            Some("old")
        );
    });
}

#[test]
fn source_inside_another_installed_version_is_rejected() {
    with_temp_jcode_home(|| {
        let source = builds_dir().unwrap().join("versions/source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join(binary_name()), b"release").unwrap();
        assert!(
            publish_prepared_build(
                &source,
                "new",
                PreparedBuildChannel::Stable,
                &source.join("launcher"),
                false
            )
            .is_err()
        );
        assert!(!builds_dir().unwrap().join("versions/new").exists());
    });
}

#[test]
fn same_file_comparison_checks_content_and_length() {
    let fixture = tempfile::tempdir().unwrap();
    let left = fixture.path().join("left");
    let right = fixture.path().join("right");
    std::fs::write(&left, vec![b'a'; 32769]).unwrap();
    std::fs::write(&right, vec![b'a'; 32769]).unwrap();
    assert!(same_file_contents(&left, &right).unwrap());
    std::fs::write(&right, vec![b'b'; 32769]).unwrap();
    assert!(!same_file_contents(&left, &right).unwrap());
    std::fs::write(&right, b"short").unwrap();
    assert!(!same_file_contents(&left, &right).unwrap());
}

#[cfg(unix)]
mod processes;
