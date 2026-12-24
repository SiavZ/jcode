// Purpose: Check preview, activation retry and restore of a group.
// Invariants: Test homes and checkouts are temporary.
// Outbound module/file tree:
// src/cli/cloud_group_tests/activation.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/cloud_group_tests.rs
// └── src/cli/cloud_move_repo_tests.rs
use super::*;

#[test]
fn group_restore_respects_unrelated_owners_and_allows_away_members() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (root, _bundle, _) = super::super::super::repo_tests::repository();
    let (stage, group) = fixture();
    let repo = snapshot_repo(root.path(), &group.coordinator, stage.path())?.unwrap();
    let mut worker = member_lease(&group.members[1], Some("source".into()));
    worker.epoch -= 1;
    worker.repo_root = Some(repo.root.clone());
    write_lease(&worker)?;
    let mut owner = worker.clone();
    owner.session_id = "unrelated".into();
    owner.away_host = None;
    write_lease(&owner)?;
    let file = root.path().join("file.txt");
    std::fs::write(&file, "live work")?;
    let restore = || {
        restore_received_repo(
            &repo,
            stage.path(),
            &group.coordinator,
            |_| false,
            || Ok(()),
        )
    };
    assert!(restore().unwrap_err().to_string().contains("unrelated"));
    assert_eq!(std::fs::read_to_string(&file)?, "live work");
    storage::remove_session_lease(&owner.session_id);
    restore()?;
    assert_eq!(std::fs::read_to_string(file)?, "original\n");
    Ok(())
}

#[test]
fn standalone_preview_leaves_an_occupied_checkout_and_staging_untouched() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (root, stage, repo) = super::super::super::repo_tests::repository();
    let (_fixture, group) = fixture();
    let mut manifest = group.members[0].manifest.clone();
    manifest.repo = Some(repo.clone());
    let mut owner = member_lease(&group.members[1], None);
    owner.repo_root = Some(repo.root);
    write_lease(&owner)?;
    storage::write_json(&stage.path().join("manifest.json"), &manifest)?;
    std::fs::copy(
        _fixture.path().join("members/coordinator/session.json"),
        stage.path().join("session.json"),
    )?;
    std::fs::write(root.path().join("file.txt"), "staged")?;
    git(root.path(), &["add", "file.txt"])?;
    std::fs::write(root.path().join("file.txt"), "unstaged")?;
    std::fs::write(root.path().join("new.txt"), "untracked")?;
    let index = std::fs::read(root.path().join(".git/index"))?;
    let head = git(root.path(), &["rev-parse", "HEAD"])?;
    let dir = stage.path().to_owned();
    assert_eq!(receive_session(stage, true)?.snapshot, Some(repo.snapshot));
    assert!(!dir.exists());
    assert!(!inbox_dir()?.join("coordinator.4").exists());
    assert_eq!(std::fs::read(root.path().join(".git/index"))?, index);
    assert_eq!(git(root.path(), &["rev-parse", "HEAD"])?, head);
    assert_eq!(
        std::fs::read_to_string(root.path().join("file.txt"))?,
        "unstaged"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("new.txt"))?,
        "untracked"
    );
    assert!(replace::reject_owners(root.path()).is_err());
    Ok(())
}

#[test]
fn activation_retry_preserves_new_history_even_when_staging_survived() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (stage, group) = fixture();
    let member = &group.members[0];
    let id = &member.manifest.session_id;
    let stale = inbox_dir()?.join(format!("{id}.4"));
    std::fs::create_dir_all(&stale)?;
    storage::write_json(&stale.join("manifest.json"), &member.manifest)?;
    std::fs::copy(
        stage.path().join("members/coordinator/session.json"),
        stale.join("session.json"),
    )?;
    write_lease(&member_lease(member, None))?;
    let path = session::session_path(id)?;
    let journal = session::session_journal_path_from_snapshot(&path);
    storage::write_json(&path, &serde_json::json!({"title":"newer"}))?;
    std::fs::write(&journal, "new turn")?;
    run_activate(id, 4)?;
    assert_eq!(std::fs::read_to_string(&journal)?, "new turn");
    assert_eq!(read_json::<serde_json::Value>(&path)?["title"], "newer");
    Ok(())
}

#[cfg(unix)]
#[test]
fn snapshot_failure_preserves_the_previous_journal() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let session = session::Session::create_with_id("incoming".into(), None, None);
    let path = session::session_path(&session.id)?;
    std::fs::create_dir_all(&path)?;
    let journal = session::session_journal_path_from_snapshot(&path);
    std::fs::write(&journal, "original")?;
    assert!(install_session(&session, tempfile::tempdir()?.path()).is_err());
    assert_eq!(std::fs::read_to_string(journal)?, "original");
    Ok(())
}

#[test]
fn preview_cannot_abort_a_preparing_group() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (_stage, group) = fixture();
    let directory = group_dir(&group.coordinator)?;
    write_lease(&member_lease(root(&group)?, Some("cloud-test".into())))?;
    let target = Target {
        host: Some("cloud-test".into()),
        ..Default::default()
    };
    let journal = Journal {
        group,
        previous: vec![None; 3],
        phase: Phase::Preparing,
    };
    save_journal(&directory, &journal)?;
    let path = directory.join("journal.json");
    let before = std::fs::read(&path)?;
    let error = run_migrate(Some("coordinator"), &target, false, true, &[]).unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error:#}");
    assert_eq!(std::fs::read(&path)?, before);
    Ok(())
}

#[test]
fn partially_installed_session_stays_blocked_until_activation_retry() -> Result<()> {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (root, _bundle, _) = super::super::super::repo_tests::repository();
    let (source, group) = fixture();
    let member = &group.members[0];
    let id = &member.manifest.session_id;
    let staged = inbox_dir()?.join(format!("{id}.4"));
    std::fs::create_dir_all(inbox_dir()?)?;
    let stage = tempfile::tempdir_in(inbox_dir()?)?;
    let mut manifest = member.manifest.clone();
    manifest.repo = snapshot_repo(root.path(), id, stage.path())?;
    storage::write_json(&stage.path().join("manifest.json"), &manifest)?;
    for file in ["session.json", "todos.json"] {
        std::fs::copy(
            source.path().join("members/coordinator").join(file),
            stage.path().join(file),
        )?;
    }
    let file = root.path().join("file.txt");
    std::fs::write(&file, "other work")?;
    receive_session(stage, false)?;
    assert_eq!(std::fs::read_to_string(&file)?, "other work");
    // A competing migration claimed the same tree after our upload.
    let mut owner = member_lease(&group.members[1], None);
    owner.repo_root = manifest.repo.as_ref().map(|repo| repo.root.clone());
    write_lease(&owner)?;
    assert!(
        run_activate(id, 4)
            .unwrap_err()
            .to_string()
            .contains("worker")
    );
    assert!(storage::read_session_lease(id).is_none());
    assert_eq!(std::fs::read_to_string(&file)?, "other work");
    storage::remove_session_lease(&owner.session_id);
    // Fail after the transcript has been published, before the final lease.
    let todos = todo_file(id)?;
    std::fs::create_dir_all(&todos)?;
    assert!(run_activate(id, 4).is_err());
    assert!(session::session_path(id)?.exists());
    assert!(storage::session_lease_block(id, 4).is_some());
    assert!(replace::reject_owners(root.path()).is_err());
    assert_eq!(std::fs::read_to_string(&file)?, "original\n");
    assert!(run_activate(id, 3).is_err());
    std::fs::remove_dir(todos)?;
    run_activate(id, 4)?;
    assert!(storage::read_session_lease(id).unwrap().is_here());
    assert!(!staged.exists());
    std::fs::write(&file, "new work")?;
    run_activate(id, 4)?;
    assert_eq!(std::fs::read_to_string(file)?, "new work");
    Ok(())
}

#[test]
fn incremental_receive_survives_checkout_loss_before_activation() -> Result<()> {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (source, _bundle, base) = super::super::super::repo_tests::repository();
    let dest = home.root().join("checkout");
    git(
        source.path(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            ".",
            dest.to_str().unwrap(),
        ],
    )?;
    git(
        source.path(),
        &["commit", "--quiet", "--allow-empty", "-m", "next"],
    )?;
    std::fs::write(source.path().join("file.txt"), "unsaved work")?;
    let (fixture, group) = fixture();
    let mut manifest = group.members[0].manifest.clone();
    let id = &manifest.session_id;
    std::fs::create_dir_all(inbox_dir()?)?;
    let stage = tempfile::tempdir_in(inbox_dir()?)?;
    let mut repo = prepare_repo_snapshot(source.path(), id, stage.path())?.unwrap();
    create_repo_bundle(&repo, id, stage.path(), Some(&base.head))?;
    let empty = tempfile::tempdir()?;
    git(empty.path(), &["init", "--quiet"])?;
    assert!(
        git(
            empty.path(),
            &[
                "bundle",
                "verify",
                stage.path().join("repo.bundle").to_str().unwrap()
            ]
        )
        .is_err()
    );
    repo.root = dest.to_string_lossy().into_owned();
    repo.working_dir = repo.root.clone();
    manifest.repo = Some(repo.clone());
    storage::write_json(&stage.path().join("manifest.json"), &manifest)?;
    for file in ["session.json", "todos.json"] {
        std::fs::copy(
            fixture.path().join("members/coordinator").join(file),
            stage.path().join(file),
        )?;
    }
    let refs = git(&dest, &["show-ref"])?;
    let moved = home.root().join("offline");
    std::fs::rename(&dest, &moved)?;
    assert!(verify_received_repo(&repo, stage.path(), Some(id)).is_err());
    std::fs::rename(&moved, &dest)?;
    receive_session(stage, false)?;
    assert_eq!(git(&dest, &["show-ref"])?, refs);
    assert!(storage::read_session_lease(id).is_none());
    std::fs::remove_dir_all(&dest)?;
    let todos = todo_file(id)?;
    std::fs::create_dir_all(&todos)?;
    assert!(run_activate(id, manifest.epoch).is_err());
    assert_eq!(
        storage::read_session_lease(id)
            .unwrap()
            .away_host
            .as_deref(),
        Some(ACTIVATION_PENDING)
    );
    std::fs::remove_dir(&todos)?;
    std::fs::remove_dir_all(&dest)?;
    run_activate(id, manifest.epoch)?;
    assert_eq!(git(&dest, &["rev-parse", "HEAD"])?, repo.head);
    assert_eq!(
        std::fs::read_to_string(dest.join("file.txt"))?,
        "unsaved work"
    );
    assert!(storage::read_session_lease(id).unwrap().is_here());
    Ok(())
}

#[test]
fn lost_group_upload_reply_allows_only_cancelled_staging_to_be_replaced() -> Result<()> {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (source, _bundle, _) = super::super::super::repo_tests::repository();
    let (stage, mut group) = fixture();
    let repo = snapshot_repo(source.path(), &group.coordinator, stage.path())?.unwrap();
    for member in &mut group.members {
        member.manifest.repo = Some(repo.clone());
    }
    let tombstones = home.root().join("group-transfers");
    std::fs::create_dir_all(inbox_dir()?)?;
    let copy = |group: &Group| -> Result<_> {
        durable_json(&stage.path().join("group.json"), group)?;
        let selection = serde_json::from_value(group.swarm.clone())?;
        let ids = cancelled_transfers(&selection, &tombstones)?;
        durable_json(&stage.path().join("cancelled.json"), &ids)?;
        let archive = stage.path().join("move.tar");
        tar_dir(
            stage.path(),
            &archive,
            &["group.json", "members", "repo.bundle", "cancelled.json"],
        )?;
        let incoming = tempfile::tempdir_in(inbox_dir()?)?;
        untar(&archive, incoming.path())?;
        Ok(incoming)
    };
    receive_checked(copy(&group)?, |_| Ok(()))?;
    let staged = inbox_dir()?.join("coordinator.4/group.json");
    let original = std::fs::read(&staged)?;
    let mut retry = group.clone();
    retry.swarm["transfer_id"] = "new-transfer".into();
    let todos = stage.path().join("members/worker/todos.json");
    std::fs::write(&todos, r#"{"items":[]}"#)?;
    retry.members[1].todos_sha256 = Some(digest(&todos)?);
    assert!(receive_checked(copy(&retry)?, |_| Ok(())).is_err());
    let mut other = group.swarm.clone();
    other["destination_host"] = "elsewhere".into();
    durable_json(&tombstones.join("group-test.cancelled.json"), &other)?;
    assert!(receive_checked(copy(&retry)?, |_| Ok(())).is_err());
    durable_json(&tombstones.join("group-test.cancelled.json"), &group.swarm)?;
    let mut unrelated = retry.clone();
    unrelated.members[0].manifest.source_host = "another-host".into();
    assert!(receive_checked(copy(&unrelated)?, |_| Ok(())).is_err());
    let record = group_dir("coordinator")?.join("received.json");
    durable_json(&record, &group)?;
    assert!(receive_checked(copy(&retry)?, |_| Ok(())).is_err());
    std::fs::remove_file(record)?;
    for owner in [None, Some("group-activation-pending".into())] {
        write_lease(&member_lease(&group.members[1], owner))?;
        assert!(receive_checked(copy(&retry)?, |_| Ok(())).is_err());
    }
    storage::remove_session_lease("worker");
    assert!(receive_checked(copy(&retry)?, |_| bail!("import denied")).is_err());
    let corrupt = copy(&retry)?;
    std::fs::write(corrupt.path().join("repo.bundle"), "broken")?;
    assert!(receive_checked(corrupt, |_| Ok(())).is_err());
    assert_eq!(std::fs::read(&staged)?, original);
    receive_checked(copy(&retry)?, |_| Ok(()))?;
    assert_eq!(receipt(&read_json(&staged)?)?, receipt(&retry)?);
    validate(&retry, staged.parent().unwrap())?;
    receive_checked(copy(&retry)?, |_| {
        panic!("duplicate upload must be idempotent")
    })?;
    Ok(())
}
