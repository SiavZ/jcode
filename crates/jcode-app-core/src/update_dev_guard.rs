// Purpose: Decide whether installing a release would discard development commits.
// Invariants: Compare the embedded revision and fail closed when ancestry is unproven.
// Outbound module/file tree:
// crates/jcode-app-core/src/update_dev_guard.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update_dev_guard_tests.rs
// ├── crates/jcode-app-core/src/update_rate_limit.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: GitHub API [runtime]
// ├── external: anyhow [runtime]
// ├── external: git [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/update_dev_guard.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update_dev_guard_tests.rs
// ├── crates/jcode-app-core/src/update_preview.rs
// └── crates/jcode-app-core/src/update_stable.rs
//! Protect development builds from releases that do not contain their compiled commit.

use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

/// The caller has already established that this is a development build and that
/// the release's semver is newer than the build's base version. Semver alone does
/// not establish that installing it would move the running binary forward.
pub(super) fn should_install_release(release_tag: &str) -> Result<bool> {
    should_install_release_with(
        release_tag,
        jcode_build_meta::git_hash(),
        crate::build::get_repo_dir().as_deref(),
        github_comparison,
    )
}

fn should_install_release_with(
    release_tag: &str,
    current_hash: &str,
    repo: Option<&Path>,
    fallback: impl FnOnce(&str, &str) -> Result<bool>,
) -> Result<bool> {
    validate_inputs(release_tag, current_hash)?;
    if let Some(decision) = repo.and_then(|repo| local_comparison(repo, release_tag, current_hash))
    {
        return Ok(decision);
    }
    fallback(release_tag, current_hash)
}

fn validate_inputs(release_tag: &str, current_hash: &str) -> Result<()> {
    // Build metadata normally contains an abbreviated SHA-1. Also accept full
    // SHA-1/SHA-256 IDs, but never git expressions, options, or "unknown".
    if !(7..=64).contains(&current_hash.len())
        || !current_hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        bail!(
            "Cannot safely install release: the development build's compiled git hash is missing or invalid ({current_hash:?})"
        );
    }
    // Release tags are version-like names, not arbitrary revision expressions.
    // This also makes both the git argument and GitHub URL segment unambiguous.
    if release_tag.is_empty()
        || !release_tag.as_bytes()[0].is_ascii_alphanumeric()
        || !release_tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-+".contains(&byte))
        || release_tag.contains("..")
        || release_tag.ends_with('.')
        || release_tag.ends_with(".lock")
    {
        bail!("Cannot safely compare development build to invalid release tag {release_tag:?}");
    }
    Ok(())
}

/// `None` means the repository, refs, or ancestry operation is unavailable.
/// Only a proven ancestor relationship permits installing. Never use HEAD: the
/// checkout can have moved independently of the binary being updated.
fn local_comparison(repo: &Path, release_tag: &str, current_hash: &str) -> Option<bool> {
    validate_inputs(release_tag, current_hash).ok()?;
    let release = resolve_commit(repo, &format!("refs/tags/{release_tag}"))?;
    let current = resolve_commit(repo, current_hash)?;
    // A hexadecimal branch name must not stand in for the compiled object ID.
    if !current.starts_with(&current_hash.to_ascii_lowercase()) {
        return None;
    }
    if is_ancestor(repo, &release, &current)? {
        crate::logging::info(&format!(
            "Keeping development build {current_hash}: release {release_tag} is an ancestor of or identical to the compiled commit"
        ));
        return Some(false);
    }
    if is_ancestor(repo, &current, &release)? {
        return Some(true);
    }
    // Divergence (including ancestry hidden by a shallow clone) is not evidence
    // that a release is safe to install, so retain the development build.
    crate::logging::info(&format!(
        "Keeping development build {current_hash}: release {release_tag} has divergent or incomplete local ancestry"
    ));
    Some(false)
}

fn git(repo: &Path) -> Command {
    let mut command = jcode_env::command("git");
    command.current_dir(repo).env("GIT_NO_REPLACE_OBJECTS", "1");
    command
}

fn resolve_commit(repo: &Path, revision: &str) -> Option<String> {
    let output = git(repo)
        .args([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let hash = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(hash)
}

fn is_ancestor(repo: &Path, ancestor: &str, descendant: &str) -> Option<bool> {
    // Both arguments are resolved full hexadecimal IDs, never user options.
    let output = git(repo)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .output()
        .ok()?;
    match output.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

fn github_comparison(release_tag: &str, current_hash: &str) -> Result<bool> {
    let url = format!(
        "https://api.github.com/repos/{}/compare/{release_tag}...{current_hash}",
        super::GITHUB_REPO
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(super::UPDATE_CHECK_TIMEOUT)
        .user_agent("jcode-updater")
        .build()
        .context("Cannot safely install release: failed to create GitHub comparison client")?;
    let response = super::github_api_request(&client, &url)
        .send()
        .with_context(|| {
            format!("Cannot safely install release: failed to compare {release_tag} to compiled commit {current_hash} on GitHub")
        })?;
    github_response(response, release_tag, current_hash)
}

fn github_response(
    response: reqwest::blocking::Response,
    release_tag: &str,
    current_hash: &str,
) -> Result<bool> {
    if let Some(error) = super::rate_limit_error(&response) {
        return Err(error);
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        bail!(
            "Cannot safely install release: GitHub could not find release {release_tag} or compiled commit {current_hash} for comparison (404)"
        );
    }
    if !response.status().is_success() {
        bail!(
            "Cannot safely install release: GitHub comparison failed ({})",
            response.status()
        );
    }
    let comparison: serde_json::Value = response
        .json()
        .context("Cannot safely install release: invalid GitHub comparison response")?;
    let decision = comparison_decision(&comparison)?;
    if !decision {
        crate::logging::info(&format!(
            "Keeping development build {current_hash}: GitHub reports compiled commit is {} relative to release {release_tag}",
            comparison["status"].as_str().unwrap_or("unknown")
        ));
    }
    Ok(decision)
}

fn comparison_decision(comparison: &serde_json::Value) -> Result<bool> {
    // GitHub compares base...head. Here the release is base and the compiled
    // commit is head, so "behind" means the release contains the running build.
    match comparison.get("status").and_then(serde_json::Value::as_str) {
        Some("behind") => Ok(true),
        Some("ahead" | "identical" | "diverged") => Ok(false),
        status => bail!(
            "Cannot safely install release: GitHub returned an unknown or missing comparison status ({status:?})"
        ),
    }
}

#[cfg(test)]
#[path = "update_dev_guard_tests.rs"]
mod tests;
