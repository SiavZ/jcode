// Purpose: Replace the checkout on the host with the local one and keep the previous files.
// Invariants: Protected paths, linked paths and checkouts in use by a session are refused.
// Outbound module/file tree:
// src/cli/cloud_replace.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── external: uuid [runtime]
// ├── src/cli/cloud_move.rs
// └── src/cli/cloud_replace/tests.rs
//! Repository replacement bypasses session/provider-auth migration. Explicit
//! saved environment requirements are replayed separately after the swap.
use super::*;

pub(super) fn run(target: &Target, yes: bool, dry_run: bool, json: bool) -> Result<()> {
    if !yes && !dry_run {
        bail!(
            "cloud replace requires --yes to replace the cloud checkout; use --dry-run to preview first"
        );
    }
    let host = target.resolve_host()?;
    target.preflight(&host)?;
    target
        .run_remote(&host, &["cloud", "replace-receive", "--help"], None)
        .context("cloud host needs a jcode version supporting cloud replace")?;
    let stage = tempfile::tempdir()?;
    let id = format!("replace-{}", uuid::Uuid::new_v4());
    let mut repo = prepare_repo_snapshot(&std::env::current_dir()?, &id, stage.path())?
        .context("cloud replace requires a Git repository with an initial commit")?;
    // The repository archive never includes ignored files, origin credentials,
    // account files or session state. Explicit environment replay is separate.
    repo.ignored_files.clear();
    repo.origin_url = None;
    create_repo_bundle(&repo, &id, stage.path(), None)?;
    std::fs::write(stage.path().join("repo.json"), serde_json::to_vec(&repo)?)?;
    std::fs::write(stage.path().join("id"), &id)?;
    let archive = stage.path().join("replace.tar.gz");
    tar_dir(stage.path(), &archive, &["repo.json", "id", "repo.bundle"])?;
    // Not retried: a lost response must not initiate another replacement.
    let mut args = vec!["cloud", "replace-receive"];
    if dry_run {
        args.push("--dry-run");
    }
    let output = target.run_remote(&host, &args, Some(&archive))?;
    let mut report: serde_json::Value = serde_json::from_slice(&output).context(
        "replacement response lost or invalid; inspect cloud checkout and backups before retrying",
    )?;
    if !report.is_object()
        || report["dry_run"].as_bool() != Some(dry_run)
        || report["repo_root"].as_str() != Some(repo.root.as_str())
    {
        bail!("invalid replacement response; inspect cloud checkout and backups before retrying");
    }
    report["host"] = serde_json::Value::String(host.clone());
    if !dry_run {
        let synced = match environment::sync_saved(Path::new(&repo.root), target) {
            Ok(()) => true,
            Err(_) => {
                // Do not format private environment failures or retry the replacement.
                step(
                    "environment",
                    "repository replaced, but saved environment requirements need attention; use cloud env push to retry",
                );
                false
            }
        };
        report["environment_synced"] = serde_json::Value::Bool(synced);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if dry_run {
        println!(
            "Dry run OK: {} can be replaced on `{host}`. No cloud working files changed.",
            repo.root
        );
    } else {
        println!(
            "Replaced {} on `{host}`. Backup: {}. No session or provider login moved. Explicit saved environment requirements were synchronized where available.",
            repo.root,
            report["backup_path"]
                .as_str()
                .unwrap_or("none (checkout was absent)")
        );
    }
    Ok(())
}

fn same_repository(path: &Path, root: &Path) -> Result<bool> {
    let path = resolved_path(path)?;
    let root = resolved_path(root)?;
    Ok(path.starts_with(&root) || root.starts_with(&path))
}

fn reject_lease(root: &Path, lease: &storage::SessionLease) -> Result<()> {
    if (lease.is_here()
        || matches!(
            lease.away_host.as_deref(),
            Some("return-pending" | ACTIVATION_PENDING | "group-activation-pending")
        ))
        && match lease.repo_root.as_deref() {
            Some(path) => same_repository(Path::new(path), root)?,
            None => true,
        }
    {
        bail!(
            "repository is owned by cloud session {}; inactivity does not release its unreturned work. On the source machine run `jcode cloud return --session {} --refs-only`, then retry replacement. This preserves cloud work as Git refs without changing your local checkout and permanently fences the old cloud owner. If return was interrupted, rerun the same command to finish recovery; do not delete the lease",
            lease.session_id,
            lease.session_id
        );
    }
    Ok(())
}

fn reject_active_session(root: &Path, id: &str, working_dir: Option<&str>) -> Result<()> {
    if match working_dir {
        Some(path) => same_repository(Path::new(path), root)?,
        None => true,
    } {
        bail!("repository may be in use by active cloud session {id}; stop it before replacing");
    }
    Ok(())
}

pub(super) fn reject_owners(root: &Path) -> Result<()> {
    reject_other_owners(root, |_| false)
}

// Different session IDs (and nested paths) can target the same checkout.
// Serialize the owner scan with publishing pending leases or swapping the tree.
pub(super) fn lock_owners() -> Result<std::fs::File> {
    let home = storage::jcode_dir()?;
    std::fs::create_dir_all(&home)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("cloud_checkout.lock"))?;
    file.lock()?;
    Ok(file)
}

pub(super) fn reject_other_owners(
    root: &Path,
    own_reservation: impl Fn(&storage::SessionLease) -> bool,
) -> Result<()> {
    if let Some(dir) = storage::session_leases_dir() {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("cannot inspect cloud session leases"),
        };
        for entry in entries.into_iter().flatten() {
            let entry = entry?;
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let lease = storage::read_session_lease(id)
                .with_context(|| format!("cannot inspect cloud session lease {id}"))?;
            if lease.session_id != id || !own_reservation(&lease) {
                reject_lease(root, &lease)?;
            }
        }
    }
    for presence in storage::session_presence() {
        let id = presence.session_id;
        let sess = session::Session::load(&id).with_context(|| {
            format!("cannot verify repository for active session {id}; refusing replacement")
        })?;
        reject_active_session(root, &id, sess.working_dir.as_deref())?;
    }
    Ok(())
}

fn resolved_path(path: &Path) -> Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = path.parent().context("repository path has no parent")?;
            let name = path
                .file_name()
                .context("repository path has no filename")?;
            Ok(resolved_path(parent)?.join(name))
        }
        Err(error) => Err(error).context("cannot resolve replacement destination"),
    }
}

#[cfg(test)]
mod path_error_tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn repository_comparison_propagates_symlink_loops() {
        let temp = tempfile::tempdir().unwrap();
        let loop_path = temp.path().join("loop");
        std::os::unix::fs::symlink("loop", &loop_path).unwrap();
        assert!(same_repository(&loop_path, temp.path()).is_err());
        assert!(reject_active_session(temp.path(), "active", loop_path.to_str()).is_err());
    }

    #[test]
    fn repository_comparison_resolves_expected_missing_paths() {
        let temp = tempfile::tempdir().unwrap();
        assert!(same_repository(&temp.path().join("absent/child"), temp.path()).unwrap());
    }
}

fn validate_destination(root: &Path) -> Result<()> {
    if !root.is_absolute()
        || root.parent().is_none()
        || root.file_name().is_none()
        || root
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("invalid replacement repository path");
    }
    match root.symlink_metadata() {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                bail!("replacement destination must be a directory, not a symlink or file");
            }
            match root.join(".git").symlink_metadata() {
                Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
                    bail!(
                        "cannot replace a linked worktree or repository with external Git metadata"
                    );
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).context("cannot inspect repository metadata"),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("cannot inspect replacement destination"),
    }
    let resolved = resolved_path(root)?;
    for protected in [jcode_env::home_dir(), Some(storage::jcode_dir()?)]
        .into_iter()
        .flatten()
    {
        if resolved_path(&protected)?.starts_with(&resolved) {
            bail!("cannot replace a home or Jcode state directory, or one of its ancestors");
        }
    }
    Ok(())
}

/// Rename an existing folder to a unique sibling, so nothing in it is overwritten.
pub(super) fn set_aside(root: &Path) -> Result<PathBuf> {
    validate_destination(root)?;
    let parent = root.parent().context("repository path has no parent")?;
    let filename = root
        .file_name()
        .context("repository path has no filename")?;
    let backup = parent.join(format!(
        "{}.jcode-backup-{}",
        filename.to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    std::fs::rename(root, &backup).context("preserve existing cloud checkout")?;
    Ok(backup)
}

fn install(repo: &RepoManifest, bundle: &Path, id: &str) -> Result<Option<PathBuf>> {
    let root = Path::new(&repo.root);
    validate_destination(root)?;
    reject_owners(root)?;
    let parent = root.parent().context("repository path has no parent")?;
    let filename = root
        .file_name()
        .context("repository path has no filename")?;
    std::fs::create_dir_all(parent)?;
    // Keep the lock inode, even after unlocking, so concurrent callers cannot
    // lock different inodes. This lock also survives a receiver crash safely.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(parent.join(format!(
            ".{}.jcode-replace.lock",
            filename.to_string_lossy()
        )))?;
    lock.try_lock()
        .context("another replacement is already running for this checkout")?;
    let prepared = tempfile::Builder::new()
        .prefix(".jcode-replace-")
        .tempdir_in(parent)?;
    let mut staged = repo.clone();
    staged.root = prepared
        .path()
        .join("checkout")
        .to_string_lossy()
        .into_owned();
    restore_repo(
        &staged,
        bundle,
        &prepared.path().join("no-ignored-files"),
        id,
    )?;
    validate_destination(root)?;
    let _owners = lock_owners()?;
    reject_owners(root)?;
    let exists = match root.symlink_metadata() {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).context("cannot inspect checkout before backup"),
    };
    let backup = if exists { Some(set_aside(root)?) } else { None };
    if let Err(error) = std::fs::rename(&staged.root, root) {
        if let Some(backup) = &backup {
            std::fs::rename(backup, root).with_context(|| {
                format!(
                    "replacement failed ({error}); original remains at {}",
                    backup.display()
                )
            })?;
        }
        return Err(error.into());
    }
    Ok(backup)
}

pub(super) fn receive(dry_run: bool) -> Result<()> {
    let stage = tempfile::tempdir()?;
    let archive = stage.path().join("incoming.tar.gz");
    let mut file = std::fs::File::create(&archive)?;
    std::io::copy(&mut std::io::stdin(), &mut file)?;
    untar(&archive, stage.path())?;
    let repo: RepoManifest = read_json(&stage.path().join("repo.json"))?;
    let id = std::fs::read_to_string(stage.path().join("id"))?;
    if !id.starts_with("replace-") || uuid::Uuid::parse_str(&id[8..]).is_err() {
        bail!("invalid replacement id");
    }
    if !repo.ignored_files.is_empty() || repo.origin_url.is_some() {
        bail!("repository-only replacement cannot import ignored files or origin credentials");
    }
    let backup = if dry_run {
        validate_destination(Path::new(&repo.root))?;
        reject_owners(Path::new(&repo.root))?;
        let mut preview = repo.clone();
        preview.root = stage.path().join("preview").to_string_lossy().into_owned();
        restore_repo(
            &preview,
            &stage.path().join("repo.bundle"),
            &stage.path().join("no-ignored-files"),
            &id,
        )?;
        None
    } else {
        install(&repo, &stage.path().join("repo.bundle"), &id)?
    };
    println!(
        "{}",
        serde_json::json!({"repo_root": repo.root, "backup_path": backup, "dry_run": dry_run})
    );
    Ok(())
}

#[cfg(test)]
#[path = "cloud_replace/tests.rs"]
mod tests;
