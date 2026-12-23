// Purpose: Resume asset downloads and install verified releases or pinned source builds.
// Invariants: Check source identity and the authentication gate before publication and require preview checksums.
// Outbound module/file tree:
// crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update_metadata.rs
// ├── crates/jcode-app-core/src/update_preview.rs
// ├── crates/jcode-app-core/src/update_termux.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-update-core/src/lib.rs
// ├── external: GitHub [runtime]
// ├── external: anyhow [runtime]
// ├── external: cargo [runtime]
// ├── external: flate2 [runtime]
// ├── external: git [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tar [runtime]
// └── external: tempfile [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/update/download_tests.rs
// ├── crates/jcode-app-core/src/update_preview_tests.rs
// └── crates/jcode-app-core/src/update_tests.rs
use super::*;

pub(super) fn verify_asset_checksum_if_available(
    client: &reqwest::blocking::Client,
    release: &GitHubRelease,
    asset: &GitHubAsset,
    bytes: &[u8],
) -> Result<()> {
    let Some(checksum_asset) = checksum_asset(release) else {
        if is_prerelease_tag(&release.tag_name) {
            anyhow::bail!("Preview release is missing SHA256SUMS");
        }
        crate::logging::info(&format!(
            "Release {} does not include SHA256SUMS; skipping checksum verification",
            release.tag_name
        ));
        return Ok(());
    };

    let response = client
        .get(&checksum_asset.browser_download_url)
        .send()
        .context("Failed to download SHA256SUMS")?;
    if !response.status().is_success() {
        anyhow::bail!("SHA256SUMS download failed: {}", response.status());
    }
    let contents = response.text().context("Failed to read SHA256SUMS")?;
    verify_asset_checksum_text(&contents, &asset.name, bytes)?;
    crate::logging::info(&format!("Verified SHA256 checksum for {}", asset.name));
    Ok(())
}

pub fn install_prepared_update_blocking(
    update: &PreparedUpdate,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    match update {
        PreparedUpdate::None { .. } => anyhow::bail!("No update to install"),
        PreparedUpdate::Stable { release, .. } => {
            download_and_install_blocking_with_progress(release, on_progress)
        }
        PreparedUpdate::MainSource { latest_sha, .. } => install_main_source_update_blocking(
            latest_sha,
            &format!("https://github.com/{GITHUB_REPO}.git"),
        ),
    }
}

pub(super) fn install_main_source_update_blocking(
    latest_sha: &str,
    remote: &str,
) -> Result<PathBuf> {
    let started = Instant::now();
    let root = source_build_root()?;
    fs::create_dir_all(&root)?;
    // Serialize the shared checkout through the gate and immutable copy without
    // blocking other build-store users during compilation.
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".update.lock"))?;
    lock.try_lock()
        .context("Could not lock the source update checkout")?;
    let repo_dir = source_build_repo_dir()?;
    checkout_source(&repo_dir, remote, latest_sha)?;
    let path = build_from_source(&repo_dir, latest_sha)?;
    jcode_build_support::run_auth_regression_gate(&repo_dir)?;
    anyhow::ensure!(
        build::current_git_hash_full(&repo_dir)? == latest_sha
            && !build::is_working_tree_dirty(&repo_dir)?,
        "Source checkout changed during update"
    );
    let _store_lock = jcode_build_support::acquire_build_store_lock()?;
    let (version, versioned) =
        jcode_build_support::install_local_binary(&path, &format!("main-{latest_sha}"))
            .context("Failed to install built binary")?;
    publish_update_channels(&version)?;
    let mut metadata = UpdateMetadata::load().unwrap_or_default();
    metadata.installed_version = Some(version);
    metadata.installed_from = Some("source".to_string());
    metadata.last_check = SystemTime::now();
    metadata.save()?;
    record_source_update_duration(started.elapsed());
    Ok(versioned)
}

fn checkout_source(repo_dir: &Path, remote: &str, sha: &str) -> Result<()> {
    validate_source_sha(sha)?;
    fs::create_dir_all(repo_dir)?;
    let git = |args: &[&str]| -> Result<()> {
        let output = jcode_env::command("git")
            .args(args)
            .current_dir(repo_dir)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    };
    if !repo_dir.join(".git").exists() {
        git(&["init", "-q"])?;
    } else {
        anyhow::ensure!(
            !build::is_working_tree_dirty(repo_dir)?,
            "Source update checkout has local changes"
        );
    }
    git(&["fetch", "--depth=1", "--no-tags", remote, sha])?;
    git(&["checkout", "--detach", sha])
}

fn build_from_source(repo_dir: &Path, latest_sha: &str) -> Result<PathBuf> {
    crate::logging::info("Main channel: building with cargo...");
    let output = jcode_env::command("cargo")
        .args(["build", "--release", "--locked"])
        .env("CARGO_TARGET_DIR", repo_dir.join("target"))
        .current_dir(repo_dir)
        .env("JCODE_RELEASE_BUILD", "1")
        .env("JCODE_BUILD_GIT_HASH", latest_sha)
        .output()
        .context("Failed to run cargo build")?;

    if !output.status.success() {
        anyhow::bail!(
            "cargo build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let binary = build::release_binary_path(repo_dir);
    if !binary.exists() {
        anyhow::bail!("Built binary not found at {}", binary.display());
    }

    Ok(binary)
}

/// Download an asset into memory, retrying with HTTP Range resume so a slow or
/// flaky connection recovers instead of restarting from zero.
///
/// Returns the full asset bytes plus the best-known total size (for callers
/// that want a final size). Progress callbacks are invoked across retries using
/// the cumulative bytes already on disk, so the UI never appears to go
/// backwards when a stalled connection reconnects.
pub(super) fn download_asset_with_resume(
    client: &reqwest::blocking::Client,
    download_url: &str,
    total_hint: Option<u64>,
    on_progress: &mut impl FnMut(DownloadProgress),
) -> Result<(Vec<u8>, Option<u64>)> {
    let mut bytes: Vec<u8> =
        Vec::with_capacity(total_hint.unwrap_or_default().min(usize::MAX as u64) as usize);
    let mut total = total_hint;
    let mut next_progress_at = 0_u64;
    let mut last_error: Option<anyhow::Error> = None;
    // Count only *consecutive stalls* (attempts that made no forward progress).
    // A slow-but-advancing download resets this and keeps resuming, so it can
    // take as long as it needs; only a genuinely stuck connection gives up.
    let mut stalls = 0_usize;
    let mut attempt = 0_usize;

    on_progress(DownloadProgress {
        downloaded: 0,
        total,
    });

    while stalls < DOWNLOAD_MAX_ATTEMPTS {
        attempt += 1;
        let resume_from = bytes.len() as u64;
        let mut request = client.get(download_url);
        if resume_from > 0 {
            // Ask the server to continue where we left off.
            request = request.header(reqwest::header::RANGE, format!("bytes={}-", resume_from));
        }

        let response = match request.send() {
            Ok(response) => response,
            Err(err) => {
                last_error = Some(anyhow::anyhow!("Failed to download update: {}", err));
                log_download_retry(attempt, resume_from, &err);
                stalls += 1;
                continue;
            }
        };

        let status = response.status();
        if resume_from > 0 && status == reqwest::StatusCode::OK {
            // Server ignored the Range header and is resending from the start;
            // discard the partial buffer so we don't corrupt the result.
            bytes.clear();
            next_progress_at = 0;
        } else if resume_from > 0 && status != reqwest::StatusCode::PARTIAL_CONTENT {
            last_error = Some(anyhow::anyhow!(
                "Resume request returned unexpected status {}",
                status
            ));
            log_download_retry_status(attempt, resume_from, status);
            stalls += 1;
            continue;
        } else if !status.is_success() {
            last_error = Some(anyhow::anyhow!("Download failed: {}", status));
            log_download_retry_status(attempt, resume_from, status);
            stalls += 1;
            continue;
        }

        // Establish the total size. For a 206 response, content-length is the
        // remaining bytes, so prefer the original hint / Content-Range total.
        if total.is_none() {
            total = content_range_total(&response).or_else(|| {
                if status == reqwest::StatusCode::PARTIAL_CONTENT {
                    response
                        .content_length()
                        .map(|len| len.saturating_add(bytes.len() as u64))
                } else {
                    response.content_length()
                }
            });
        }

        let before = bytes.len() as u64;
        let read_result = read_response_into(
            response,
            &mut bytes,
            &mut next_progress_at,
            total,
            on_progress,
        );
        let made_progress = bytes.len() as u64 > before;

        match read_result {
            Ok(()) => {
                let downloaded = bytes.len() as u64;
                // If we know the total and fell short, treat as a stall and retry.
                if let Some(total) = total
                    && downloaded < total
                {
                    last_error = Some(anyhow::anyhow!(
                        "Download ended early ({} of {} bytes)",
                        downloaded,
                        total
                    ));
                    log_download_retry_short(attempt, downloaded, total);
                    stalls = if made_progress { 0 } else { stalls + 1 };
                    continue;
                }
                on_progress(DownloadProgress { downloaded, total });
                return Ok((bytes, total));
            }
            Err(err) => {
                let downloaded = bytes.len() as u64;
                crate::logging::warn(&format!(
                    "Update download attempt {} stream error at {} bytes: {}; retrying with resume",
                    attempt, downloaded, err
                ));
                last_error = Some(err);
                stalls = if made_progress { 0 } else { stalls + 1 };
                continue;
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        anyhow::anyhow!(
            "Download stalled with no progress after {} attempts",
            DOWNLOAD_MAX_ATTEMPTS
        )
    }))
}

fn read_response_into(
    mut response: reqwest::blocking::Response,
    bytes: &mut Vec<u8>,
    next_progress_at: &mut u64,
    total: Option<u64>,
    on_progress: &mut impl FnMut(DownloadProgress),
) -> Result<()> {
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = response
            .read(&mut buffer)
            .context("Failed to read download")?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        let downloaded = bytes.len() as u64;
        if downloaded >= *next_progress_at || total.is_some_and(|total| downloaded >= total) {
            on_progress(DownloadProgress { downloaded, total });
            *next_progress_at = downloaded.saturating_add(DOWNLOAD_PROGRESS_UPDATE_STEP);
        }
    }
    Ok(())
}

fn content_range_total(response: &reqwest::blocking::Response) -> Option<u64> {
    // Content-Range: bytes 200-1023/1024
    response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit('/').next())
        .and_then(|total| total.trim().parse::<u64>().ok())
}

fn log_download_retry(attempt: usize, resume_from: u64, err: &impl std::fmt::Display) {
    crate::logging::warn(&format!(
        "Update download attempt {}/{} failed at {} bytes: {}; retrying with resume",
        attempt, DOWNLOAD_MAX_ATTEMPTS, resume_from, err
    ));
}

fn log_download_retry_status(attempt: usize, resume_from: u64, status: reqwest::StatusCode) {
    crate::logging::warn(&format!(
        "Update download attempt {}/{} got status {} at {} bytes; retrying with resume",
        attempt, DOWNLOAD_MAX_ATTEMPTS, status, resume_from
    ));
}

fn log_download_retry_short(attempt: usize, downloaded: u64, total: u64) {
    crate::logging::warn(&format!(
        "Update download attempt {}/{} ended early ({} of {} bytes); retrying with resume",
        attempt, DOWNLOAD_MAX_ATTEMPTS, downloaded, total
    ));
}

pub fn download_and_install_blocking_with_progress(
    release: &GitHubRelease,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    let started = Instant::now();
    let asset = platform_asset(release)?;

    let download_url = asset.browser_download_url.clone();

    // The `timeout` here applies per request. Since each retry below is a
    // separate request, this acts as a *per-attempt* budget rather than a cap
    // on the whole asset: a slow-but-progressing download resumes via HTTP
    // Range across attempts (up to DOWNLOAD_MAX_ATTEMPTS), so it can complete
    // even when a single attempt would not finish in time. A genuinely hung
    // connection is still bounded by the per-attempt timeout.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_ATTEMPT_TIMEOUT)
        .user_agent("jcode-updater")
        .build()?;

    let total_hint = Some(asset._size);
    let (bytes, _total) =
        download_asset_with_resume(&client, &download_url, total_hint, &mut on_progress)?;

    verify_asset_checksum_if_available(&client, release, asset, &bytes)?;

    install_release_payload(release, asset, &bytes, started)
}

pub(super) fn install_release_payload(
    release: &GitHubRelease,
    asset: &GitHubAsset,
    bytes: &[u8],
    started: Instant,
) -> Result<PathBuf> {
    let payload = tempfile::tempdir()?;
    let binary = payload.path().join(build::binary_name());
    if asset.name.ends_with(".tar.gz") {
        let gz = flate2::read::GzDecoder::new(bytes);
        for entry in tar::Archive::new(gz).entries()? {
            let mut entry = entry?;
            let path = entry.path()?;
            if path.components().count() != 1 || !entry.header().entry_type().is_file() {
                continue;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            let dest = if name == get_asset_name() {
                binary.clone()
            } else {
                payload.path().join(name)
            };
            anyhow::ensure!(!dest.exists(), "Duplicate release file: {}", dest.display());
            entry.unpack(&dest)?;
        }
        anyhow::ensure!(
            binary.is_file(),
            "Could not find jcode binary inside tar.gz archive"
        );
    } else {
        fs::write(&binary, bytes).context("Failed to write temp file")?;
    }

    // Patch the private copy only. An installed version may already be running.
    patch_termux_interpreter_if_needed(&binary)?;
    let version = release.tag_name.trim_start_matches('v');
    let _store_lock = jcode_build_support::acquire_build_store_lock()?;
    let versioned_path = jcode_build_support::install_prepared_payload(payload.path(), version)?;
    publish_update_channels(version)?;
    let mut metadata = UpdateMetadata::load().unwrap_or_default();
    metadata.installed_version = Some(release.tag_name.clone());
    metadata.installed_from = Some(asset.browser_download_url.clone());
    metadata.last_check = SystemTime::now();
    metadata.save()?;
    record_release_update_duration(started.elapsed());
    Ok(versioned_path)
}
