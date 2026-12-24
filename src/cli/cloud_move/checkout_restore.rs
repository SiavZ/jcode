// Purpose: Restore a received repository snapshot at its original path.
// Invariants: A checkout owned by another session is refused. Existing local changes are saved in a rescue ref first.
// Outbound module/file tree:
// src/cli/cloud_move/checkout_restore.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── src/cli/cloud_move.rs
// └── src/cli/cloud_replace.rs
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

use super::{
    RepoManifest, SNAPSHOT_REF_PREFIX, git, git_env, identity_env, now_secs, replace,
    restore_repo_contents, snapshot_worktree_tree,
};
use crate::storage;

pub(super) fn restore_received_repo(
    repo: &RepoManifest,
    stage: &Path,
    session_id: &str,
    own_reservation: impl Fn(&storage::SessionLease) -> bool,
    reserve: impl FnOnce() -> Result<()>,
) -> Result<()> {
    {
        let _owners = replace::lock_owners()?;
        replace::reject_other_owners(Path::new(&repo.root), own_reservation)?;
        reserve()?;
    }
    let restored = restore_repo(
        repo,
        &stage.join("repo.bundle"),
        &stage.join("ignored.tar"),
        session_id,
    )?;
    if restored != repo.snapshot {
        bail!("restored repository snapshot mismatch");
    }
    Ok(())
}

/// Cloud side: materialize the snapshot at the same absolute path.
pub(super) fn restore_repo(
    repo: &RepoManifest,
    bundle: &Path,
    ignored_tar: &Path,
    session_id: &str,
) -> Result<String> {
    let root = PathBuf::from(&repo.root);
    let bundle_str = bundle.to_string_lossy().to_string();
    let snap_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/outgoing");
    if root.join(".git").exists() {
        // Existing checkout (an earlier move, dry run, or return). Overwrite
        // only when its working state still equals a snapshot jcode itself
        // placed or exported here. Anything else is work that never came back.
        let scratch = tempfile::tempdir()?;
        let current = snapshot_worktree_tree(&root, scratch.path())?;
        let mut known: Vec<String> = ["base", "outgoing"]
            .iter()
            .filter_map(|name| {
                git(
                    &root,
                    &[
                        "rev-parse",
                        &format!("{SNAPSHOT_REF_PREFIX}/{session_id}/{name}^{{tree}}"),
                    ],
                )
                .ok()
            })
            .collect();
        // A different session that already returned exported this exact state
        // back, so nothing here is unreturned work. Sessions still living on
        // this host are excluded: their working files are live.
        let exported = git(
            &root,
            &["for-each-ref", "--format=%(refname)", SNAPSHOT_REF_PREFIX],
        )
        .unwrap_or_default();
        for refname in exported.lines() {
            let Some(other) = refname
                .strip_prefix("refs/jcode-cloud/")
                .and_then(|rest| rest.strip_suffix("/outgoing"))
            else {
                continue;
            };
            if other == session_id
                || storage::read_session_lease(other).is_some_and(|lease| lease.is_here())
            {
                continue;
            }
            if let Ok(tree) = git(&root, &["rev-parse", &format!("{refname}^{{tree}}")]) {
                known.push(tree);
            }
        }
        let head_tree = git(&root, &["rev-parse", "HEAD^{tree}"]).ok();
        // An empty checkout holds nothing that could be lost.
        let empty_tree = git(&root, &["hash-object", "-t", "tree", "--stdin"])
            .context("identify empty checkout before restoring")?;
        if !known.contains(&current)
            && head_tree.as_deref() != Some(current.as_str())
            && empty_tree != current
        {
            // Preserve the unreturned state as a durable commit instead of
            // refusing. Orphaned work from older sessions otherwise blocks
            // every later move into this checkout. The rescue ref keeps the
            // full tree (tracked and untracked) recoverable on this host.
            let stamp = now_secs();
            let rescue_ref = format!("{SNAPSHOT_REF_PREFIX}/rescued/{stamp}-{session_id}");
            let message = format!("jcode cloud: unreturned work rescued before {session_id}");
            let mut args = vec!["commit-tree", current.as_str(), "-m", message.as_str()];
            if head_tree.is_some() {
                args.extend(["-p", "HEAD"]);
            }
            let rescued = git_env(&root, &args, &identity_env(&root)).and_then(|commit| {
                git(&root, &["update-ref", &rescue_ref, &commit])?;
                Ok(commit)
            });
            match rescued {
                Ok(commit) => eprintln!(
                    "[cloud receive] preserved unreturned work in {} as {rescue_ref} ({commit})",
                    repo.root
                ),
                Err(error) => {
                    eprintln!("[cloud receive] could not preserve unreturned work: {error:#}");
                    refuse_unreturned(&root, repo)?;
                }
            }
        }
    } else {
        // Without Git no rescue ref can hold these files, so keep the whole folder.
        let occupied = match std::fs::read_dir(&root) {
            Ok(mut entries) => entries.next().is_some(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("inspect {} on the cloud host", repo.root));
            }
        };
        if occupied {
            let saved = replace::set_aside(&root)?;
            eprintln!(
                "[cloud receive] {} was not a Git checkout; kept it as {}",
                repo.root,
                saved.display()
            );
        }
        std::fs::create_dir_all(&root)
            .with_context(|| format!("create {} on the cloud host", repo.root))?;
        git(&root, &["init", "--quiet"])?;
        if let Some(url) = &repo.origin_url {
            let _ = git(&root, &["remote", "add", "origin", url]);
        }
    }
    restore_repo_contents(repo, &root, &bundle_str, &snap_ref, ignored_tar, session_id)
}

fn refuse_unreturned(root: &Path, repo: &RepoManifest) -> Result<()> {
    {
        {
            let root = root.to_path_buf();
            let owners = git(
                &root,
                &["for-each-ref", "--format=%(refname)", SNAPSHOT_REF_PREFIX],
            )
            .unwrap_or_default();
            let mut owners: Vec<&str> = owners
                .lines()
                .filter_map(|name| name.strip_prefix("refs/jcode-cloud/"))
                .filter_map(|name| name.strip_suffix("/base"))
                .collect();
            owners.sort_unstable();
            owners.dedup();
            let recovery = if owners.len() == 1 {
                format!(
                    "Run `jcode cloud return --session {}` locally to recover that session's work first",
                    owners[0]
                )
            } else {
                "Run `jcode cloud where` to identify the earlier session, then `jcode cloud return --session <id>` locally to recover its work first".to_string()
            };
            bail!(
                "{} on the cloud host has changes that were never returned; refusing to overwrite. {recovery}. No cloud working files were overwritten",
                repo.root,
            );
        }
    }
}
