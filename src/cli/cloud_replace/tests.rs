// Purpose: Check replace guards, preserved files and durable returns.
// Invariants: Isolated tests run again in a child process by their exact test name.
// Outbound module/file tree:
// src/cli/cloud_replace/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/args.rs
// ├── src/cli/cloud_move_repo_tests.rs
// └── src/cli/cloud_replace.rs
use super::*;

#[test]
fn replacement_requires_confirmation_before_contacting_cloud() {
    let error = run(&Target::default(), false, false, false).unwrap_err();
    assert!(error.to_string().contains("--yes"));
}

#[test]
fn replacement_rejects_protected_and_linked_paths() {
    // validate_destination reads JCODE_HOME and HOME again; hold them still.
    let _lock = crate::storage::lock_test_env();
    assert!(validate_destination(Path::new("/")).is_err());
    assert!(validate_destination(Path::new("relative/repo")).is_err());
    assert!(validate_destination(Path::new("/tmp/../repo")).is_err());
    assert!(validate_destination(&storage::jcode_dir().unwrap()).is_err());
    if let Some(home) = jcode_env::home_dir() {
        assert!(validate_destination(&home).is_err());
    }
    let temp = tempfile::tempdir().unwrap();
    let checkout = temp.path().join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    std::fs::write(checkout.join(".git"), "gitdir: elsewhere").unwrap();
    assert!(validate_destination(&checkout).is_err());
    #[cfg(unix)]
    {
        let link = temp.path().join("symlink");
        std::os::unix::fs::symlink(&checkout, &link).unwrap();
        assert!(validate_destination(&link).is_err());
    }
}

// Ownership discovery uses process-global storage. Run filesystem cases in
// a child with a private home rather than changing env in parallel tests.
fn isolated(name: &str) -> bool {
    if jcode_env::var("JCODE_REPLACE_TEST_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("cli::cloud_move::replace::tests::{name}"),
            "--nocapture",
        ])
        .env("JCODE_HOME", home.path())
        .env("JCODE_REPLACE_TEST_CHILD", name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

#[test]
fn replacement_rejects_other_session_ownership() {
    let mut lease = storage::SessionLease {
        session_id: "another-session".into(),
        epoch: 3,
        away_host: None,
        repo_root: Some("/repository".into()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: String::new(),
    };
    let root = Path::new("/repository");
    assert!(
        reject_lease(root, &lease)
            .unwrap_err()
            .to_string()
            .contains("another-session")
    );
    lease.away_host = Some("returned".into());
    // Historical returns have no completion receipt and must remain usable.
    assert!(reject_lease(root, &lease).is_ok());
    lease.away_host = Some("return-pending".into());
    let error = reject_lease(root, &lease).unwrap_err().to_string();
    assert!(error.contains("jcode cloud return --session another-session --refs-only"));
    assert!(error.contains("do not delete the lease"));
    lease.away_host = Some("returned-complete".into());
    assert!(reject_lease(root, &lease).is_ok());
    lease.away_host = None;
    lease.repo_root = Some("/unrelated".into());
    assert!(reject_lease(root, &lease).is_ok());
    lease.repo_root = None;
    assert!(reject_lease(root, &lease).is_err());
    assert!(reject_active_session(root, "different-session", Some("/repository/nested")).is_err());
    assert!(reject_active_session(root, "different-session", Some("/unrelated")).is_ok());
    assert!(reject_active_session(root, "unknown-session", None).is_err());
}

#[test]
fn durable_return_replays_original_work_after_replacement() {
    if isolated("durable_return_replays_original_work_after_replacement") {
        return;
    }
    let (cloud, _stage, _) = super::super::repo_tests::repository();
    std::fs::write(cloud.path().join("cloud-only"), "unreturned work").unwrap();
    let id = "recover-session";
    let mut sess = session::Session::create_with_id(id.into(), None, None);
    sess.working_dir = Some(cloud.path().to_string_lossy().into_owned());
    sess.migration_epoch = 1;
    sess.save_prepared().unwrap();
    storage::write_session_lease(&storage::SessionLease {
        session_id: id.into(),
        epoch: 1,
        away_host: None,
        repo_root: sess.working_dir.clone(),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: String::new(),
    })
    .unwrap();
    let original = export_return_archive(id, 2, true).unwrap();
    let lease = storage::read_session_lease(id).unwrap();
    assert_eq!(lease.away_host.as_deref(), Some("return-pending"));
    assert!(reject_lease(cloud.path(), &lease).is_err());
    assert!(complete_return(id, 1).is_err());
    complete_return(id, 2).unwrap();
    complete_return(id, 2).unwrap(); // Lost completion response is retryable.
    let lease = storage::read_session_lease(id).unwrap();
    assert!(reject_lease(cloud.path(), &lease).is_ok());
    let (_source, stage, mut repo) = source();
    repo.root = cloud.path().to_string_lossy().into_owned();
    let backup = install(&repo, &stage.path().join("repo.bundle"), "replacement")
        .unwrap()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(backup.join("cloud-only")).unwrap(),
        "unreturned work"
    );
    assert!(!cloud.path().join("cloud-only").exists());
    assert_eq!(export_return_archive(id, 2, true).unwrap(), original);
    let archive = tempfile::tempdir().unwrap();
    let tar = archive.path().join("return.tar");
    std::fs::write(&tar, &original).unwrap();
    untar(&tar, archive.path()).unwrap();
    let manifest: MoveManifest = read_json(&archive.path().join("manifest.json")).unwrap();
    let snapshot = manifest.repo.unwrap().snapshot;
    git(
        cloud.path(),
        &[
            "fetch",
            archive.path().join("repo.bundle").to_str().unwrap(),
            &snapshot,
        ],
    )
    .unwrap();
    assert_eq!(
        git(cloud.path(), &["show", &format!("{snapshot}:cloud-only")]).unwrap(),
        "unreturned work"
    );
    assert!(
        run_cli(super::super::super::args::CloudCommand::CancelReturn {
            session: id.into(),
            epoch: 2
        })
        .is_err()
    );
    // Even a leftover staged activation cannot revive the old owner.
    let staged = inbox_dir().unwrap().join(format!("{id}.1"));
    std::fs::create_dir_all(staged).unwrap();
    assert!(
        run_activate(id, 1)
            .unwrap_err()
            .to_string()
            .contains("stale activation")
    );
    std::fs::remove_file(return_state_path(id, 2, "export.tar").unwrap()).unwrap();
    assert!(
        export_return_archive(id, 2, true)
            .unwrap_err()
            .to_string()
            .contains("possibly replaced checkout")
    );
}

#[test]
fn legacy_export_does_not_require_completion_and_pending_export_can_cancel() {
    if isolated("legacy_export_does_not_require_completion_and_pending_export_can_cancel") {
        return;
    }
    for (id, require_completion) in [("legacy-client", false), ("new-client", true)] {
        let mut sess = session::Session::create_with_id(id.into(), None, None);
        sess.working_dir = None;
        sess.migration_epoch = 1;
        sess.save_prepared().unwrap();
        storage::write_session_lease(&storage::SessionLease {
            session_id: id.into(),
            epoch: 1,
            away_host: None,
            repo_root: None,
            last_sync_snapshot: None,
            last_sync_head: None,
            updated_at: String::new(),
        })
        .unwrap();
        let bytes = export_return_archive(id, 2, require_completion).unwrap();
        let lease = storage::read_session_lease(id).unwrap();
        assert_eq!(
            lease.away_host.as_deref(),
            Some(if require_completion {
                "return-pending"
            } else {
                "returned"
            })
        );
        let archive = tempfile::tempdir().unwrap();
        let tar = archive.path().join("return.tar");
        std::fs::write(&tar, bytes).unwrap();
        untar(&tar, archive.path()).unwrap();
        assert_eq!(
            archive.path().join("return-completion-v1").exists(),
            require_completion
        );
        if require_completion {
            let cancel = |epoch| {
                run_cli(super::super::super::args::CloudCommand::CancelReturn {
                    session: id.into(),
                    epoch,
                })
            };
            cancel(2).unwrap();
            cancel(2).unwrap();
            assert!(cancel(1).is_err());
            assert!(cancel(3).is_err());
            assert!(export_return_archive(id, 2, true).is_err());
            assert!(storage::read_session_lease(id).unwrap().is_here());
            assert!(!return_state_path(id, 2, "export.tar").unwrap().exists());
        } else {
            assert!(reject_lease(Path::new("/repo"), &lease).is_ok());
        }
    }
}

#[test]
fn durable_return_state_is_private_and_rejects_path_traversal() {
    assert!(return_state_path("../escape", 1, "export.tar").is_err());
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("return/export.tar");
    write_return_state(&path, b"first").unwrap();
    write_return_state(&path, b"second").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[test]
fn replacement_refuses_live_owners_without_touching_checkout() {
    if isolated("replacement_refuses_live_owners_without_touching_checkout") {
        return;
    }
    let (_source, stage, mut repo) = source();
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("precious"), "keep").unwrap();
    repo.root = root.to_string_lossy().into_owned();
    let lease = storage::SessionLease {
        session_id: "different-session".into(),
        epoch: 1,
        away_host: None,
        repo_root: Some(repo.root.clone()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: String::new(),
    };
    storage::write_session_lease(&lease).unwrap();
    assert!(
        install(&repo, &stage.path().join("repo.bundle"), "replacement")
            .unwrap_err()
            .to_string()
            .contains("different-session")
    );
    storage::remove_session_lease("different-session");
    let mut sess = session::Session::create_with_id("live-other-session".into(), None, None);
    sess.working_dir = Some(root.join("nested").to_string_lossy().into_owned());
    sess.save().unwrap();
    storage::register_active_pid(&sess.id, std::process::id());
    assert!(
        install(&repo, &stage.path().join("repo.bundle"), "replacement")
            .unwrap_err()
            .to_string()
            .contains("live-other-session")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("precious")).unwrap(),
        "keep"
    );
    assert!(
        !destination.path().read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("backup"))
    );
}

#[test]
fn replacement_cli_has_no_session_or_auth_arguments() {
    use crate::cli::args::{CloudCommand, Command, parse_args};
    let args = parse_args(["jcode", "cloud", "replace", "--host", "test-host", "--json"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Command::Cloud(CloudCommand::Replace { json: true, .. }))
    ));
    assert!(parse_args(["jcode", "cloud", "replace", "--session", "live"]).is_err());
    assert!(parse_args(["jcode", "cloud", "replace", "--allow-active"]).is_err());
}

fn source() -> (tempfile::TempDir, tempfile::TempDir, RepoManifest) {
    let (root, stage, _) = super::super::repo_tests::repository();
    std::fs::write(root.path().join("file.txt"), "local changes\n").unwrap();
    std::fs::write(root.path().join("untracked.txt"), "new local file\n").unwrap();
    let repo = snapshot_repo(root.path(), "replacement", stage.path())
        .unwrap()
        .unwrap();
    (root, stage, repo)
}

#[test]
fn replacement_preserves_entire_previous_checkout() {
    if isolated("replacement_preserves_entire_previous_checkout") {
        return;
    }
    let (_source, stage, mut repo) = source();
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("cloud-only"), "precious cloud work").unwrap();
    std::fs::write(root.join(".env"), "cloud secret").unwrap();
    repo.root = root.to_string_lossy().into_owned();
    let backup = install(&repo, &stage.path().join("repo.bundle"), "replacement")
        .unwrap()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(backup.join("cloud-only")).unwrap(),
        "precious cloud work"
    );
    assert_eq!(
        std::fs::read_to_string(backup.join(".env")).unwrap(),
        "cloud secret"
    );
    assert!(!root.join("cloud-only").exists());
    assert!(!root.join(".env").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("file.txt")).unwrap(),
        "local changes\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("untracked.txt")).unwrap(),
        "new local file\n"
    );
    assert_eq!(git(&root, &["rev-parse", "HEAD"]).unwrap(), repo.head);
    assert!(!git(&root, &["status", "--porcelain"]).unwrap().is_empty());
}

#[test]
fn replacement_creates_absent_checkout() {
    if isolated("replacement_creates_absent_checkout") {
        return;
    }
    let (_source, stage, mut repo) = source();
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("missing-parent/repo");
    repo.root = root.to_string_lossy().into_owned();
    assert!(
        install(&repo, &stage.path().join("repo.bundle"), "replacement")
            .unwrap()
            .is_none()
    );
    assert!(root.join(".git").is_dir());
    assert!(root.join("untracked.txt").is_file());
}

#[test]
fn invalid_bundle_never_moves_existing_checkout() {
    if isolated("invalid_bundle_never_moves_existing_checkout") {
        return;
    }
    let (_source, stage, mut repo) = source();
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("precious"), "keep").unwrap();
    repo.root = root.to_string_lossy().into_owned();
    std::fs::write(stage.path().join("bad.bundle"), "not a bundle").unwrap();
    assert!(install(&repo, &stage.path().join("bad.bundle"), "replacement").is_err());
    assert_eq!(
        std::fs::read_to_string(root.join("precious")).unwrap(),
        "keep"
    );
    assert!(
        !destination.path().read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("backup"))
    );
}

#[test]
fn repository_ownership_includes_subdirectories_and_ancestors() {
    assert!(same_repository(Path::new("/repo/subdir"), Path::new("/repo")).unwrap());
    assert!(same_repository(Path::new("/repo"), Path::new("/repo/subdir")).unwrap());
    assert!(!same_repository(Path::new("/repo-other"), Path::new("/repo")).unwrap());
}
