// Purpose: Merge the cloud snapshot into the local checkout.
// Invariants: Local edits are merged, never dropped. A conflict leaves the work tree as it was and keeps the cloud refs.
// Outbound module/file tree:
// src/cli/cloud_move/return_merge.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use std::path::Path;

use super::{
    MergeOutcome, RepoManifest, SNAPSHOT_REF_PREFIX, git, git_env, identity_env, run_ok,
    snapshot_worktree_tree,
};

/// Local side of return: fetch the cloud snapshot as refs and 3-way merge it
/// into the current local state (which may have moved on meanwhile).
pub(super) fn merge_back(
    root: &Path,
    session_id: &str,
    remote: &RepoManifest,
    bundle: &Path,
    base_snapshot: Option<&str>,
    refs_only: bool,
) -> Result<MergeOutcome> {
    let cloud_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/cloud");
    let cloud_head_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/cloud-head");
    let bundle_str = bundle.to_string_lossy().to_string();
    let snap_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/outgoing");
    let mut specs = vec![format!("+{snap_ref}:{cloud_ref}")];
    if let Some(branch) = &remote.branch {
        specs.push(format!("+refs/heads/{branch}:{cloud_head_ref}"));
    }
    let mut fetch = jcode_env::command("git");
    fetch
        .arg("-C")
        .arg(root)
        .args(["fetch", "--quiet", &bundle_str])
        .args(&specs);
    run_ok(fetch, "git fetch cloud bundle")?;
    let cloud_snapshot = remote.snapshot.clone();

    if base_snapshot == Some(cloud_snapshot.as_str()) {
        return Ok(MergeOutcome::Unchanged);
    }
    if refs_only {
        return Ok(MergeOutcome::RefsOnly { cloud_snapshot });
    }

    // Step 1: commits. If the cloud branch strictly moved ahead of the
    // local branch, fast-forward the local branch ref without touching the
    // working tree yet.
    let local_head = git(root, &["rev-parse", "HEAD"])?;
    let local_branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok();
    let cloud_head = remote.head.clone();
    let same_branch = local_branch.is_some() && local_branch == remote.branch;
    let mut new_head = local_head.clone();
    if same_branch && cloud_head != local_head {
        if git(
            root,
            &["merge-base", "--is-ancestor", &local_head, &cloud_head],
        )
        .is_ok()
        {
            new_head = cloud_head.clone();
        } else if git(
            root,
            &["merge-base", "--is-ancestor", &cloud_head, &local_head],
        )
        .is_ok()
        {
            // Local already contains the cloud commits.
        } else {
            // Both sides committed. Leave commits alone, merge trees only.
            // The cloud commits remain reachable from `cloud-head`.
        }
    }

    // Step 2: working tree. 3-way merge of trees:
    //   base   = snapshot both sides agreed on at move time
    //   ours   = current local working tree (as a temp snapshot)
    //   theirs = cloud working tree snapshot
    let base = base_snapshot
        .map(str::to_string)
        .or_else(|| git(root, &["merge-base", &local_head, &cloud_snapshot]).ok())
        .context("cannot find a merge base with the cloud work")?;
    let staging = tempfile::tempdir()?;
    let ours = snapshot_worktree_tree(root, staging.path())?;
    // The departure snapshot can include uncommitted work, so HEAD is not
    // necessarily the base. Make two unreferenced children of that snapshot
    // for Git versions that support merge-tree --write-tree but not --merge-base.
    let identity = identity_env(root);
    let child = |tree: &str| {
        git_env(
            root,
            &[
                "commit-tree",
                tree,
                "-p",
                &base,
                "-m",
                "jcode cloud merge input",
            ],
            &identity,
        )
    };
    let local_input = child(&ours)?;
    let cloud_input = child(&format!("{cloud_snapshot}^{{tree}}"))?;
    let output = jcode_env::command("git")
        .arg("-C")
        .arg(root)
        .args([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            &local_input,
            &cloud_input,
        ])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split_terminator('\0');
    let tree = fields.next().unwrap_or_default();
    if tree.is_empty() || !matches!(output.status.code(), Some(0 | 1)) {
        bail!(
            "git merge-tree failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // Exit 1 means conflict even when Git reports no individual file names.
    // Leave the checkout and index alone and keep the cloud work in its ref.
    if !output.status.success() {
        return Ok(MergeOutcome::Conflicts {
            cloud_snapshot,
            files: fields.map(str::to_string).collect(),
        });
    }

    // Apply: check out the merged tree, then move the branch (if
    // fast-forwarded), so the rest shows as uncommitted changes. `read-tree
    // -m -u` with two trees refuses to overwrite files that differ from the old
    // tree, so we go from the "ours" tree we just captured (== current worktree).
    let index = staging.path().join("apply.index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    git_env(root, &["read-tree", &ours], &env)?;
    // A fresh index has no stat data, so every file looks modified. Refresh
    // it against the worktree (which equals `ours`) so two-way read-tree can
    // update files safely.
    let _ = git_env(root, &["update-index", "-q", "--refresh"], &env);
    git_env(root, &["read-tree", "-m", "-u", &ours, tree], &env)?;
    // Only after the files: a branch ahead of them would make the next commit
    // undo the cloud work.
    if new_head != local_head
        && let Some(branch) = &local_branch
    {
        git(
            root,
            &[
                "update-ref",
                &format!("refs/heads/{branch}"),
                &new_head,
                &local_head,
            ],
        )?;
    }
    // Real index: reflect new HEAD, keep changes unstaged like before.
    git(root, &["reset", "--quiet", "--mixed", &new_head])?;
    // Files deleted by the merge that were untracked locally are handled by
    // read-tree -u. Report.
    Ok(MergeOutcome::Applied {
        cloud_snapshot,
        branch: local_branch,
        head: new_head,
    })
}
