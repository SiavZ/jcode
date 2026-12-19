// Purpose: Acquire local or pinned Git sources, resolve confined subdirectories and publish staged file trees.
// Invariants: Validate pins and paths before use, reject symlinks and special files and omit repository metadata during copy.
// Outbound module/file tree:
// crates/jcode-base/src/plugin/source.rs
// ├── external: anyhow [runtime]
// ├── external: git [runtime]
// ├── external: jcode_env [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tempfile [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/plugin/source.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/dependencies.rs
// ├── crates/jcode-base/src/plugin/dependencies/transaction.rs
// └── crates/jcode-base/src/plugin/source_tests.rs
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

pub(super) fn acquire(source: &str, target: &Path) -> Result<PathBuf> {
    ensure!(
        !source.chars().any(|c| c.is_control()),
        "invalid repository source"
    );
    let path = Path::new(source);
    if source_is_local(source) {
        let root = path.canonicalize()?;
        return Ok(if root.is_file() {
            root.parent()
                .and_then(Path::parent)
                .context("invalid marketplace path")?
                .to_path_buf()
        } else {
            root
        });
    }
    let url = if source.starts_with("https://")
        || source.starts_with("ssh://")
        || source.starts_with("git@")
    {
        source.to_owned()
    } else {
        let parts: Vec<_> = source.split('/').collect();
        ensure!(
            parts.len() == 2
                && parts.iter().all(|s| !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
            "unsupported marketplace source"
        );
        format!("https://github.com/{source}.git")
    };
    ensure!(
        !url.contains('\n') && !url.contains('\0'),
        "invalid repository URL"
    );
    acquire_git(&url, target, None, None)
}

// Callers classify the source before entering this helper. In particular, remote
// objects must never consult Path::exists and accidentally become local sources.
pub(super) fn acquire_git(
    url: &str,
    target: &Path,
    git_ref: Option<&str>,
    sha: Option<&str>,
) -> Result<PathBuf> {
    validate_git_pin(git_ref, sha)?;
    let mut command = git_command();
    command.args(["clone", "--no-checkout"]);
    // A SHA is authoritative even when a branch/tag is also declared (REA Xbs).
    if sha.is_none()
        && let Some(git_ref) = git_ref
    {
        command.args(["--branch", git_ref]);
    }
    let output = command
        .arg("--")
        .arg(url)
        .arg(target)
        .output()
        .context("launching git clone")?;
    ensure!(output.status.success(), "git clone failed");
    let revision = sha.unwrap_or("HEAD");
    if let Some(sha) = sha {
        // Some servers permit fetching a pinned commit not reachable from the
        // advertised branch tips. Never silently substitute the default HEAD.
        if git_output(target, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).is_err() {
            git_output(target, &["fetch", "--no-tags", "--", "origin", sha])?;
        }
    }
    let commit = git_output(
        target,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )?;
    if let Some(sha) = sha {
        ensure!(
            commit.eq_ignore_ascii_case(sha),
            "plugin commit SHA verification failed"
        );
    }
    git_output(target, &["checkout", "--detach", &commit, "--"])?;
    let head = git_output(target, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    ensure!(head == commit, "plugin checkout commit verification failed");
    Ok(target.canonicalize()?)
}

pub(super) fn git_command() -> Command {
    let mut command = jcode_env::command("git");
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "submodule.recurse=false",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    command
}

pub(super) fn git_output(root: &Path, args: &[&str]) -> Result<String> {
    let output = git_command()
        .current_dir(root)
        .args(args)
        .output()
        .context("launching plugin git operation")?;
    ensure!(output.status.success(), "plugin git {} failed", args[0]);
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(super) fn validate_git_pin(git_ref: Option<&str>, sha: Option<&str>) -> Result<()> {
    if let Some(git_ref) = git_ref {
        ensure!(
            !git_ref.is_empty()
                && !git_ref.starts_with('-')
                && !git_ref.chars().any(|c| c.is_whitespace() || c.is_control())
                && !git_ref.contains([':', '~', '^', '?', '*', '[', '\\'])
                && !git_ref.contains("..")
                && !git_ref.contains("@{")
                && !git_ref.ends_with('.')
                && !git_ref.ends_with('/'),
            "unsupported plugin git ref: expected a branch or tag name"
        );
    }
    if let Some(sha) = sha {
        ensure!(
            sha.len() == 40
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid plugin commit SHA: expected a full 40-character lowercase hexadecimal commit ID"
        );
    }
    Ok(())
}
pub(super) fn contained(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    ensure!(
        !path.is_absolute()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "plugin source must stay within marketplace"
    );
    let base = root.canonicalize()?;
    let result = base.join(path).canonicalize()?;
    ensure!(
        result.starts_with(&base),
        "plugin source escapes marketplace"
    );
    Ok(result)
}
pub(super) fn plugin_source(
    root: &Path,
    source: &serde_json::Value,
    target: &Path,
) -> Result<PathBuf> {
    if let Some(s) = source.as_str() {
        return contained(root, s);
    }
    let kind = source
        .get("source")
        .and_then(|v| v.as_str())
        .context("invalid plugin source")?;
    let remote = match kind {
        "github" => source.get("repo"),
        "url" | "git-subdir" => source.get("url"),
        _ => bail!("unsupported plugin source: {kind}"),
    }
    .and_then(|v| v.as_str())
    .context("missing plugin repository")?;
    let object = source
        .as_object()
        .context("plugin source must be a string or object")?;
    let allowed: &[&str] = match kind {
        "github" => &["source", "repo", "ref", "sha"],
        "url" => &["source", "url", "ref", "sha"],
        "git-subdir" => &["source", "url", "path", "ref", "sha"],
        _ => bail!("unsupported plugin source: {kind}"),
    };
    for key in object.keys() {
        ensure!(
            allowed.contains(&key.as_str()),
            "unsupported plugin source option '{key}' for {kind}; subdirectories require source 'git-subdir' with 'path'"
        );
    }
    let string_option = |key: &str| -> Result<Option<&str>> {
        object
            .get(key)
            .map(|value| {
                value
                    .as_str()
                    .with_context(|| format!("plugin source '{key}' must be a string"))
            })
            .transpose()
    };
    let git_ref = string_option("ref")?;
    let sha = string_option("sha")?;
    validate_git_pin(git_ref, sha)?;
    let subdir = if kind == "git-subdir" {
        let path = string_option("path")?.context("git-subdir source requires 'path'")?;
        validate_subdir(path)?;
        Some(path)
    } else {
        None
    };
    match kind {
        "github" => ensure!(
            valid_github_repo(remote),
            "github plugin source must be owner/repo"
        ),
        "url" | "git-subdir" => ensure!(
            valid_remote_url(remote) || (kind == "git-subdir" && valid_github_repo(remote)),
            "URL plugin source must be an HTTPS or SSH git repository"
        ),
        _ => unreachable!(),
    }
    let repository = if kind == "github" || (kind == "git-subdir" && valid_github_repo(remote)) {
        format!("https://github.com/{remote}.git")
    } else {
        remote.to_owned()
    };
    // Remote object provenance is authoritative, even if a URL-shaped local
    // directory happens to exist in the process working directory.
    let checkout = acquire_git(&repository, target, git_ref, sha)?;
    match subdir {
        Some(path) => git_subdir(&checkout, path),
        None => Ok(checkout),
    }
}

fn validate_subdir(relative: &str) -> Result<()> {
    let path = Path::new(relative);
    ensure!(
        !relative.is_empty()
            && !relative.contains('\\')
            && !relative.chars().any(|c| c.is_control())
            && !path.is_absolute()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "git-subdir path must stay within repository"
    );
    Ok(())
}

pub(super) fn git_subdir(checkout: &Path, relative: &str) -> Result<PathBuf> {
    validate_subdir(relative)?;
    let base = checkout.canonicalize()?;
    let mut cursor = base.clone();
    for component in Path::new(relative).components() {
        cursor.push(component.as_os_str());
        ensure!(
            !fs::symlink_metadata(&cursor)?.file_type().is_symlink(),
            "git-subdir path must not traverse symlinks"
        );
    }
    let result = contained(&base, relative)?;
    ensure!(result.is_dir(), "git-subdir path must be a directory");
    Ok(result)
}
pub(super) fn valid_github_repo(source: &str) -> bool {
    let parts: Vec<_> = source.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && !part.starts_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}
pub(super) fn source_is_local(source: &str) -> bool {
    !valid_remote_url(source) && Path::new(source).exists()
}
pub(super) fn valid_remote_url(source: &str) -> bool {
    (source.starts_with("https://") || source.starts_with("ssh://") || source.starts_with("git@"))
        && !source.chars().any(|c| c.is_whitespace() || c.is_control())
}
pub(super) fn publish_tree(source: &Path, target: &Path) -> Result<()> {
    let parent = target.parent().context("missing copy destination parent")?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let content = stage.path().join("content");
    copy_tree(source, &content)?;
    ensure!(!target.exists(), "copy destination exists");
    fs::rename(content, target)?;
    Ok(())
}
pub(super) fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    ensure!(
        !fs::symlink_metadata(source)?.file_type().is_symlink(),
        "symlink plugin content rejected"
    );
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let kind = entry.file_type()?;
        ensure!(!kind.is_symlink(), "symlink plugin content rejected");
        let dest = target.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?
        } else if kind.is_file() {
            fs::copy(entry.path(), dest)?;
        } else {
            bail!("special file in plugin content")
        }
    }
    Ok(())
}
