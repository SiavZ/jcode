// Purpose: Resolve GitHub releases, source revisions and installable platform assets.
// Invariants: Honor endpoint overrides only in a sandbox and require full commit identifiers.
// Outbound module/file tree:
// crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/update_dev_guard.rs
// ├── crates/jcode-app-core/src/update_github_auth_tests.rs
// ├── crates/jcode-app-core/src/update_metadata.rs
// ├── crates/jcode-app-core/src/update_preview.rs
// ├── crates/jcode-app-core/src/update_rate_limit.rs
// ├── crates/jcode-app-core/src/update_stable.rs
// ├── crates/jcode-app-core/src/update_termux.rs
// ├── crates/jcode-app-core/src/update_tests.rs
// ├── crates/jcode-base/src/github.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-update-core/src/lib.rs
// ├── external: GitHub API [runtime]
// ├── external: anyhow [runtime]
// ├── external: git [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_host.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/update/download_tests.rs
// ├── crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/update_dev_guard.rs
// ├── crates/jcode-app-core/src/update_github_auth_tests.rs
// ├── crates/jcode-app-core/src/update_preview.rs
// ├── crates/jcode-app-core/src/update_preview_tests.rs
// ├── crates/jcode-app-core/src/update_stable.rs
// ├── crates/jcode-app-core/src/update_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── src/cli/hot_exec/install_update.rs
// ├── src/cli/hot_exec/source_update.rs
// └── src/cli/startup/update_check.rs
use crate::build;
use crate::storage;
use anyhow::{Context, Result};
use jcode_update_core::{
    BACKGROUND_UPDATE_THRESHOLD, estimate_release_update_duration, estimate_source_update_duration,
    format_duration_estimate, get_asset_name, summarize_git_pull_failure, update_estimate,
    verify_asset_checksum_text, version_is_newer,
};
pub use jcode_update_core::{
    DownloadProgress, GIT_PULL_DIVERGED_SUMMARY, GitHubAsset, GitHubRelease, PreparedUpdate,
    UpdateCheckResult, UpdateEstimate, format_download_progress_bar, summarize_update_error,
    summary_is_divergence,
};

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[path = "update_dev_guard.rs"]
mod update_dev_guard;
#[path = "update_metadata.rs"]
mod update_metadata;
#[path = "update_rate_limit.rs"]
mod update_rate_limit;
pub use update_metadata::UpdateMetadata;
use update_metadata::{record_release_update_duration, record_source_update_duration};
pub use update_rate_limit::{RATE_LIMIT_ERROR_PREFIX, is_rate_limit_error};
use update_rate_limit::{clear_rate_limit_backoff, rate_limit_error};

const GITHUB_REPO: &str = "1jehuang/jcode";

const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// Time allowed for the initial TCP/TLS connect to the download host.
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Total wall-clock budget for a single download *attempt*.
///
/// This is intentionally a per-attempt budget, not a budget for the whole
/// asset. The old code used a single 120s total timeout for the entire
/// transfer, so on a slow link a multi-megabyte asset could never finish: it
/// was killed mid-stream, the partial bytes were discarded, and every relaunch
/// restarted from zero. We now cap each attempt and resume via HTTP Range, so
/// a slow-but-progressing download completes across several attempts while a
/// genuinely hung connection still gets bounded.
const DOWNLOAD_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(120);
/// How many *consecutive* stalled attempts (attempts that made no forward
/// progress) to tolerate before giving up. Any attempt that downloads new
/// bytes resets this counter, so a slow-but-progressing download keeps
/// resuming via HTTP Range for as long as it needs; only a genuinely stuck
/// connection eventually fails.
const DOWNLOAD_MAX_ATTEMPTS: usize = 10;
const DOWNLOAD_PROGRESS_UPDATE_STEP: u64 = 1_048_576;

pub fn is_release_build() -> bool {
    jcode_build_meta::is_release_build()
}

fn current_update_semver() -> &'static str {
    jcode_build_meta::update_semver()
}

fn release_is_update_with(
    release: &str,
    current: &str,
    release_build: bool,
    dev_guard: impl FnOnce() -> Result<bool>,
) -> Result<bool> {
    if !version_is_newer(release, current) {
        return Ok(false);
    }
    if release_build {
        return Ok(true);
    }
    dev_guard()
}

fn source_build_root() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("builds").join("source"))
}

fn source_build_repo_dir() -> Result<PathBuf> {
    Ok(source_build_root()?.join("jcode"))
}

pub fn should_auto_update() -> bool {
    should_auto_update_with(
        jcode_env::var("JCODE_NO_AUTO_UPDATE").is_ok(),
        is_release_build(),
        || std::env::current_exe().ok(),
        crate::logging::info,
    )
}

fn should_auto_update_with(
    disabled: bool,
    release_build: bool,
    current_exe: impl FnOnce() -> Option<PathBuf>,
    log_skip_reason: impl FnOnce(&str),
) -> bool {
    if disabled || !release_build {
        return false;
    }

    if let Some(exe) = current_exe()
        && let Some(reason) = auto_update_git_repo_skip_reason(&exe)
    {
        log_skip_reason(reason);
        return false;
    }

    true
}

pub fn run_git_pull_ff_only(repo_dir: &Path, quiet: bool) -> Result<()> {
    let mut cmd = jcode_env::command("git");
    cmd.arg("pull").arg("--ff-only");
    if quiet {
        cmd.arg("-q");
    }
    let output = cmd
        .current_dir(repo_dir)
        .output()
        .context("Failed to run git pull")?;

    if output.status.success() {
        Ok(())
    } else {
        anyhow::bail!("{}", summarize_git_pull_failure(&output.stderr));
    }
}

fn is_inside_git_repo(path: &std::path::Path) -> bool {
    let mut dir = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };

    while let Some(d) = dir {
        if d.join(".git").exists() {
            return true;
        }
        dir = d.parent();
    }
    false
}

fn auto_update_git_repo_skip_reason(path: &std::path::Path) -> Option<&'static str> {
    is_inside_git_repo(path).then_some(
        "Automatic update check skipped because the running executable is inside a Git repository. Rebuild this checkout executable, or run `jcode update` and relaunch with the installed `jcode` launcher.",
    )
}

/// Env var naming a fake "latest release" endpoint used by the self-dev update
/// rehearsal (`scripts/update_rehearsal.py`).
pub const UPDATE_RELEASE_URL_OVERRIDE_ENV: &str = "JCODE_UPDATE_RELEASE_URL";

/// Release-endpoint override for update rehearsals.
///
/// Only honored when `JCODE_HOME` points at a sandbox, so a stray environment
/// variable can never redirect a real install to an arbitrary download.
fn release_url_override() -> Option<String> {
    release_url_override_with(
        jcode_env::var(UPDATE_RELEASE_URL_OVERRIDE_ENV).ok(),
        storage::running_with_sandboxed_home(),
    )
}

fn release_url_override_with(value: Option<String>, sandboxed_home: bool) -> Option<String> {
    let value = value?.trim().to_string();
    if value.is_empty() {
        return None;
    }
    if !sandboxed_home {
        crate::logging::warn(&format!(
            "Ignoring {UPDATE_RELEASE_URL_OVERRIDE_ENV}: only honored with a sandboxed JCODE_HOME"
        ));
        return None;
    }
    Some(value)
}

pub fn fetch_latest_release_blocking() -> Result<GitHubRelease> {
    let override_url = release_url_override();
    let url = override_url.clone().unwrap_or_else(|| {
        format!(
            "https://api.github.com/repos/{}/releases/latest",
            GITHUB_REPO
        )
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(UPDATE_CHECK_TIMEOUT)
        .user_agent("jcode-updater")
        .build()?;

    let request = if override_url.is_some() {
        // Never send a GitHub token to a non-GitHub rehearsal endpoint.
        client.get(&url)
    } else {
        github_api_request(&client, &url)
    };
    let response = request.send().context("Failed to fetch release info")?;

    if response.status() == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("No releases found");
    }

    if let Some(error) = rate_limit_error(&response) {
        return Err(error);
    }

    if !response.status().is_success() {
        anyhow::bail!("GitHub API error: {}", response.status());
    }

    let release: GitHubRelease = response.json().context("Failed to parse release info")?;
    clear_rate_limit_backoff();
    Ok(release)
}

#[path = "update_preview.rs"]
mod update_preview;
#[path = "update_stable.rs"]
mod update_stable;
#[path = "update_termux.rs"]
mod update_termux;
pub use update_preview::fetch_latest_preview_blocking;
use update_preview::{
    is_prerelease_tag, prepare_preview_update_blocking, prepare_stable_update_blocking,
};
use update_termux::{patch_termux_interpreter_if_needed, running_on_termux};

fn github_api_request(
    client: &reqwest::blocking::Client,
    url: &str,
) -> reqwest::blocking::RequestBuilder {
    let request = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");

    // Authenticated requests use the user's 5000 req/h quota instead of the
    // shared unauthenticated 60 req/h per-IP bucket, which other tools on the
    // same machine or NAT can exhaust and cause spurious 403s on update
    // checks. Falls back to unauthenticated when no token is available.
    if let Some(token) = jcode_base::github::github_public_api_token() {
        request.bearer_auth(token)
    } else {
        request
    }
}

fn latest_main_sha_blocking() -> Result<String> {
    // Omitting sha selects the repository default branch. Pin its full commit
    // through installation, even if HEAD moves between discovery and fetch.
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/commits?per_page=1");
    let client = reqwest::blocking::Client::builder()
        .timeout(UPDATE_CHECK_TIMEOUT)
        .user_agent("jcode-updater")
        .build()?;

    let response = github_api_request(&client, &url)
        .send()
        .context("Failed to check default branch")?;
    if let Some(error) = rate_limit_error(&response) {
        return Err(error);
    }
    if !response.status().is_success() {
        anyhow::bail!(
            "GitHub API error checking default branch: {}",
            response.status()
        );
    }

    let commits: serde_json::Value = response.json().context("Failed to parse commit info")?;
    let sha = commits[0]["sha"]
        .as_str()
        .context("Missing default branch commit")?;
    validate_source_sha(sha)?;
    Ok(sha.to_owned())
}

fn validate_source_sha(sha: &str) -> Result<()> {
    anyhow::ensure!(
        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid default branch commit"
    );
    Ok(())
}

fn platform_asset(release: &GitHubRelease) -> Result<&GitHubAsset> {
    let asset_name = get_asset_name();
    release
        .assets
        .iter()
        .find(|a| {
            jcode_update_core::matches_release_asset(&a.name, asset_name)
                && a._size > 0
                && !a.browser_download_url.is_empty()
        })
        .ok_or_else(|| anyhow::anyhow!("No asset found for platform: {}", asset_name))
}

fn checksum_asset(release: &GitHubRelease) -> Option<&GitHubAsset> {
    release.assets.iter().find(|a| a.name == "SHA256SUMS")
}

fn prepare_release_update(release: GitHubRelease) -> Result<PreparedUpdate> {
    let current_version = jcode_build_meta::version();

    let Ok(asset) = platform_asset(&release) else {
        return Ok(PreparedUpdate::None {
            current: current_version.to_string(),
        });
    };
    let metadata = UpdateMetadata::load().unwrap_or_default();
    let duration = estimate_release_update_duration(asset._size, metadata.last_release_update_secs);
    let size_mb = asset._size as f64 / (1024.0 * 1024.0);
    let summary = format!(
        "Prebuilt update {} → {} (~{:.0} MB, {}). {}",
        current_version,
        release.tag_name,
        size_mb,
        format_duration_estimate(duration),
        if duration >= BACKGROUND_UPDATE_THRESHOLD {
            "Running in the background and will reload when it is ready."
        } else {
            "This should be quick."
        }
    );

    Ok(PreparedUpdate::Stable {
        release,
        estimate: update_estimate(summary, duration),
    })
}

fn publish_update_channels(version: &str) -> Result<()> {
    if let Err(error) = build::advance_shared_server_if_tracking_stable(version) {
        crate::logging::warn(&format!(
            "update: failed to advance shared-server channel to {}: {}",
            version, error
        ));
    }
    build::update_stable_symlink(version)?;
    if let Err(error) = build::repair_stale_shared_server_channel() {
        crate::logging::warn(&format!(
            "update: failed to repair stale shared-server channel after installing {}: {}",
            version, error
        ));
    }
    build::update_current_symlink(version)?;
    build::update_launcher_symlink_to_current()?;
    build::prune_old_versions_after_install();
    Ok(())
}

mod checks;
mod install;
pub use checks::{
    check_and_maybe_update, prepare_update_blocking, prepare_update_with_channel_blocking,
    spawn_background_session_update, spawn_background_session_update_with_channel,
};
#[cfg(test)]
use checks::{finish_update_check, prepare_source_commit};
pub use install::{download_and_install_blocking_with_progress, install_prepared_update_blocking};
#[cfg(test)]
use install::{
    download_asset_with_resume, install_main_source_update_blocking, install_release_payload,
    verify_asset_checksum_if_available,
};

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "update_github_auth_tests.rs"]
mod github_auth_tests;
