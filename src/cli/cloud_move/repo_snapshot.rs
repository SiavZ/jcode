// Purpose: Capture HEAD, uncommitted and untracked work as a git bundle.
// Invariants: The snapshot uses its own index, so the index and work tree of the user stay as they are.
// Outbound module/file tree:
// src/cli/cloud_move/repo_snapshot.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::{RepoManifest, SNAPSHOT_REF_PREFIX, Target, run_ok, shell_quote};

/// Ignored files that projects commonly need at runtime. Copied only when present
/// and small. Never copies build output.
const IGNORED_ALLOWLIST: &[&str] = &[".env", ".env.local", ".env.development", ".envrc"];
const MAX_IGNORED_FILE_BYTES: u64 = 256 * 1024;

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    git_env(dir, args, &[])
}

pub(super) fn git_env(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
) -> Result<String> {
    let mut command = jcode_env::command("git");
    command.arg("-C").arg(dir).args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().context("failed to run git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Full snapshot plus self-contained bundle (tests and fallbacks).
#[cfg(test)]
pub(super) fn snapshot_repo(
    working_dir: &Path,
    session_id: &str,
    stage: &Path,
) -> Result<Option<RepoManifest>> {
    let repo = prepare_repo_snapshot(working_dir, session_id, stage)?;
    if let Some(repo) = &repo {
        create_repo_bundle(repo, session_id, stage, None)?;
    }
    Ok(repo)
}

/// Find a bounded, locally known ancestor without modifying either repository.
/// Any unavailable/unsupported probe falls back to a self-contained bundle.
pub(super) fn common_remote_commit(
    target: &Target,
    host: &str,
    repo: &RepoManifest,
) -> Option<String> {
    if target.transport.is_some() {
        return None;
    }
    let probe = (|| -> Result<Option<String>> {
        let script = format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; git -C {} rev-list --max-count=128 HEAD",
            shell_quote(&repo.root)
        );
        let output = Target::ssh_command(host)?
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()?;
        if !output.status.success() {
            return Ok(None);
        }
        let candidates: Vec<&str> = std::str::from_utf8(&output.stdout)?
            .lines()
            .take(128)
            .filter(|line| {
                matches!(line.len(), 40 | 64) && line.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut child = jcode_env::command("git")
            .arg("-C")
            .arg(&repo.root)
            .args(["cat-file", "--batch-check=%(objectname) %(objecttype)"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = format!("{}\n", candidates.join("\n"));
        if let Err(error) = child
            .stdin
            .take()
            .context("git cat-file stdin")?
            .write_all(input.as_bytes())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.into());
        }
        let checked = child.wait_with_output()?;
        if !checked.status.success() {
            return Ok(None);
        }
        for (candidate, checked) in candidates
            .iter()
            .zip(std::str::from_utf8(&checked.stdout)?.lines())
        {
            if checked == format!("{candidate} commit")
                && *candidate != repo.head
                && git(
                    Path::new(&repo.root),
                    &["merge-base", "--is-ancestor", candidate, &repo.head],
                )
                .is_ok()
            {
                return Ok(Some((*candidate).to_string()));
            }
        }
        Ok(None)
    })();
    match probe {
        Ok(base) => base,
        Err(error) => {
            crate::logging::info(&format!(
                "cloud move: common-history probe unavailable, using full bundle: {error:#}"
            ));
            None
        }
    }
}

pub(super) fn create_repo_bundle(
    repo: &RepoManifest,
    session_id: &str,
    stage: &Path,
    base: Option<&str>,
) -> Result<()> {
    // Older receivers fetch the branch ref explicitly. Excluding the branch
    // tip omits that advertised ref, so only a strict ancestor is safe.
    let base = base.filter(|base| {
        *base != repo.head
            && git(
                Path::new(&repo.root),
                &["merge-base", "--is-ancestor", base, &repo.head],
            )
            .is_ok()
    });
    let bundle_path = stage.join("repo.bundle");
    let bundle_str = bundle_path.to_string_lossy().to_string();
    let snap_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/outgoing");
    let branch_ref = repo
        .branch
        .as_ref()
        .map(|branch| format!("refs/heads/{branch}"));
    let excluded = base.map(|base| format!("^{base}"));
    let mut args = vec!["bundle", "create", "--quiet", &bundle_str, &snap_ref];
    if let Some(branch_ref) = &branch_ref {
        args.push(branch_ref);
    }
    if let Some(excluded) = &excluded {
        args.push(excluded);
    }
    git(Path::new(&repo.root), &args)?;
    crate::logging::info(&format!(
        "cloud move: {} repository bundle, {} bytes",
        if base.is_some() {
            "incremental"
        } else {
            "full"
        },
        std::fs::metadata(&bundle_path)?.len()
    ));
    Ok(())
}

pub(super) fn prepare_repo_snapshot(
    working_dir: &Path,
    session_id: &str,
    stage: &Path,
) -> Result<Option<RepoManifest>> {
    let Ok(root) = git(working_dir, &["rev-parse", "--show-toplevel"]) else {
        return Ok(None);
    };
    let root_path = PathBuf::from(&root);
    let head = git(&root_path, &["rev-parse", "--verify", "HEAD"])
        .context("repository has no commits yet; commit once before moving")?;
    let branch = git(&root_path, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok();

    let tree = snapshot_worktree_tree(&root_path, stage)?;
    let head_tree = git(&root_path, &["rev-parse", "HEAD^{tree}"])?;
    let dirty = tree != head_tree;
    let snapshot = git_env(
        &root_path,
        &[
            "commit-tree",
            &tree,
            "-p",
            &head,
            "-m",
            &format!("jcode cloud snapshot for {session_id}"),
        ],
        &identity_env(&root_path),
    )?;
    let snap_ref = format!("{SNAPSHOT_REF_PREFIX}/{session_id}/outgoing");
    git(&root_path, &["update-ref", &snap_ref, &snapshot])?;

    // Allowlisted ignored files (for example .env) that the project needs.
    let mut ignored = Vec::new();
    for name in IGNORED_ALLOWLIST {
        let path = root_path.join(name);
        if path.is_file()
            && std::fs::metadata(&path)
                .map(|m| m.len())
                .unwrap_or(u64::MAX)
                <= MAX_IGNORED_FILE_BYTES
            && git(&root_path, &["check-ignore", "-q", name]).is_ok()
        {
            ignored.push(name.to_string());
        }
    }
    if !ignored.is_empty() {
        let mut command = jcode_env::command("tar");
        command
            .arg("-cf")
            .arg(stage.join("ignored.tar"))
            .arg("-C")
            .arg(&root_path)
            .args(&ignored);
        run_ok(command, "tar ignored files")?;
    }

    Ok(Some(RepoManifest {
        root,
        working_dir: working_dir.to_string_lossy().to_string(),
        branch,
        head,
        snapshot,
        dirty,
        origin_url: git(&root_path, &["remote", "get-url", "origin"]).ok(),
        git_user_name: git(&root_path, &["config", "user.name"]).ok(),
        git_user_email: git(&root_path, &["config", "user.email"]).ok(),
        ignored_files: ignored,
    }))
}

pub(super) fn identity_env(root: &Path) -> Vec<(&'static str, &'static std::ffi::OsStr)> {
    // commit-tree needs an identity. Only fall back when the repo has none, so
    // the user's configured identity is always used when present.
    if git(root, &["var", "GIT_COMMITTER_IDENT"]).is_ok() {
        return Vec::new();
    }
    vec![
        ("GIT_AUTHOR_NAME", std::ffi::OsStr::new("jcode snapshot")),
        (
            "GIT_AUTHOR_EMAIL",
            std::ffi::OsStr::new("snapshot@jcode.invalid"),
        ),
        ("GIT_COMMITTER_NAME", std::ffi::OsStr::new("jcode snapshot")),
        (
            "GIT_COMMITTER_EMAIL",
            std::ffi::OsStr::new("snapshot@jcode.invalid"),
        ),
    ]
}

/// Tree object for the current working tree (tracked + untracked, not ignored).
pub(super) fn snapshot_worktree_tree(root: &Path, scratch: &Path) -> Result<String> {
    let index = scratch.join("ours.index");
    let git_dir = PathBuf::from(git(root, &["rev-parse", "--absolute-git-dir"])?);
    if let Err(error) = std::fs::copy(git_dir.join("index"), &index)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error).context("failed to copy Git index for working-tree snapshot");
    }
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    git_env(root, &["add", "-A", "--", "."], &env)?;
    git_env(root, &["write-tree"], &env)
}
