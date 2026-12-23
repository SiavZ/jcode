// Purpose: Check GitHub releases, download selected assets and reconnect hosts after an update.
// Invariants: Throttle automatic lookups, require a newer release and record the version only after required files are written.
// Outbound module/file tree:
// crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/github.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: GitHub Releases API [runtime]
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: libc [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/setup.rs
// └── crates/jcode-base/src/browser_tests/installation.rs
//! Keep the browser bridge (CLI, native host, extension packages) current.
//!
//! Setup used to download the bridge only when a file was missing, so fixes
//! shipped in later bridge releases (such as multi-browser hosts, #1720) never
//! reached existing installs. jcode now records the installed release tag and,
//! at most every `CHECK_INTERVAL`, compares it with the latest GitHub release.
//! A newer release is downloaded in place, running hosts are stopped so each
//! browser's extension reconnects (after ~1.5s) to the new host, and a
//! reload is requested so unpacked Chromium extensions load the new files.
//!
//! Set `JCODE_BROWSER_AUTO_UPDATE=0` to turn the automatic check off; explicit
//! `jcode browser setup` still updates.

use super::*;

/// How often the automatic (non-setup) check may hit the GitHub API.
const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);
/// Upper bound on the release lookup, so a slow network never stalls a tool call.
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

fn installed_version_path() -> PathBuf {
    browser_dir().join(".installed-version")
}

fn last_check_path() -> PathBuf {
    browser_dir().join(".last-update-check")
}

/// Release tag of the installed bridge, `None` for installs made before jcode
/// recorded it (those are treated as outdated once).
pub fn installed_bridge_version() -> Option<String> {
    let Ok(raw) = std::fs::read_to_string(installed_version_path()) else {
        return None;
    };
    let tag = raw.trim();
    (!tag.is_empty()).then(|| tag.to_string())
}

fn record_installed_version(tag: &str) {
    if let Err(e) = std::fs::write(installed_version_path(), tag) {
        crate::logging::warn(&format!("failed to record browser bridge version: {e}"));
    }
}

/// Whether `latest` should replace `installed`. Unknown installed versions
/// update; an unparsable latest tag never does.
pub(super) fn is_newer_release(installed: Option<&str>, latest: &str) -> bool {
    let Some(latest) = parse_version(latest) else {
        return false;
    };
    match installed.and_then(parse_version) {
        Some(installed) => latest > installed,
        None => true,
    }
}

/// Whether the throttled automatic check is due, given the time of the last
/// check (`None`: never checked or unreadable).
pub(super) fn check_due(
    last_check: Option<std::time::SystemTime>,
    now: std::time::SystemTime,
) -> bool {
    match last_check {
        Some(last) => now
            .duration_since(last)
            .map_or(true, |elapsed| elapsed >= CHECK_INTERVAL),
        None => true,
    }
}

fn last_check_time() -> Option<std::time::SystemTime> {
    // A missing stamp just means no check has run yet.
    std::fs::metadata(last_check_path())
        .and_then(|m| m.modified())
        .ok()
}

fn auto_update_disabled() -> bool {
    matches!(
        jcode_env::var("JCODE_BROWSER_AUTO_UPDATE").as_deref(),
        Ok("0") | Ok("false") | Ok("off") | Ok("no")
    )
}

/// Fetch the latest bridge release JSON.
pub(super) async fn fetch_latest_release() -> Result<serde_json::Value> {
    let client = jcode_provider_core::shared_http_client();
    let mut request = client
        .get(GITHUB_API_LATEST)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json");
    // Avoid the shared unauthenticated 60 req/h per-IP GitHub bucket when a
    // token is available (see crate::github).
    if let Some(token) = crate::github::github_public_api_token() {
        request = request.bearer_auth(token);
    }
    request
        .send()
        .await?
        .error_for_status()
        .context("GitHub rejected the bridge release lookup")?
        .json()
        .await
        .context("Failed to fetch latest release info")
}

/// Outcome of an update check, for setup logs and tool notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeUpdate {
    /// Installed bridge is the latest release.
    Current,
    /// Downloaded `to` (previously `from`, unknown for older installs).
    Updated { from: Option<String>, to: String },
    /// Check skipped (throttled, disabled, or bridge not installed).
    Skipped,
}

impl BridgeUpdate {
    pub fn describe(&self) -> Option<String> {
        match self {
            BridgeUpdate::Updated {
                from: Some(from),
                to,
            } => Some(format!("Updated the browser bridge from {from} to {to}.")),
            BridgeUpdate::Updated { from: None, to } => {
                Some(format!("Updated the browser bridge to {to}."))
            }
            _ => None,
        }
    }
}

/// Update the installed bridge when a newer release exists.
///
/// `force` (setup) skips the throttle and the opt-out. Only installed bridges
/// are updated; first-time installs stay an explicit setup step.
pub async fn update_bridge_if_newer(kind: BrowserKind, force: bool) -> Result<BridgeUpdate> {
    if !browser_binary_path().exists() || !host_binary_path().exists() {
        return Ok(BridgeUpdate::Skipped);
    }
    if !force
        && (auto_update_disabled() || !check_due(last_check_time(), std::time::SystemTime::now()))
    {
        return Ok(BridgeUpdate::Skipped);
    }
    // Stamp before the network call so a failing or slow GitHub is retried at
    // the next interval instead of on every browser action.
    if let Err(e) = std::fs::create_dir_all(browser_dir())
        .and_then(|()| std::fs::write(last_check_path(), chrono::Utc::now().to_rfc3339()))
    {
        crate::logging::warn(&format!("failed to stamp browser bridge update check: {e}"));
    }

    let release = tokio::time::timeout(CHECK_TIMEOUT, fetch_latest_release())
        .await
        .context("Timed out checking for a browser bridge update")??;
    let Some(latest) = release["tag_name"].as_str().map(str::to_string) else {
        anyhow::bail!("Latest bridge release has no tag");
    };
    let installed = installed_bridge_version();
    if !is_newer_release(installed.as_deref(), &latest) {
        return Ok(BridgeUpdate::Current);
    }

    download_bridge_release(&release, kind).await?;
    restart_running_hosts().await;
    Ok(BridgeUpdate::Updated {
        from: installed,
        to: latest,
    })
}

/// Make browsers pick up a freshly downloaded bridge. Asking the extension to
/// reload first loads new unpacked extension files (Chromium) and drops its
/// native-messaging port; stopping the old hosts covers extensions too old to
/// know `reload`. Either way the extension reconnects and the browser spawns
/// the new host binary.
async fn restart_running_hosts() {
    let bin = browser_binary_path();
    if let Ok(Some(output)) =
        run_browser_cli_capped(&bin, &["reload"], std::time::Duration::from_secs(5), None).await
        && output.status.success()
    {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    stop_hosts_running(&host_binary_path());
}

/// Terminate native host processes started from `host`. The browser restarts
/// a host on the extension's next connect attempt.
pub(super) fn stop_hosts_running(host: &std::path::Path) {
    #[cfg(target_os = "linux")]
    {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return;
        };
        for entry in entries.flatten() {
            let Some(Ok(pid)) = entry.file_name().to_str().map(str::parse::<i32>) else {
                continue;
            };
            let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else {
                continue;
            };
            // The binary was just replaced, so hosts still running the old
            // one report "<path> (deleted)". A host the reloaded extension
            // already spawned from the new binary has no suffix and is kept.
            let exe = exe.to_string_lossy();
            let Some(old) = exe.strip_suffix(" (deleted)") else {
                continue;
            };
            if std::path::Path::new(old) == host {
                // SAFETY: plain signal to a process we matched by executable.
                if let Err(error) = jcode_sys::kill(pid, libc::SIGTERM)
                    && error.raw_os_error() != Some(libc::ESRCH)
                {
                    crate::logging::warn(&format!("Cannot stop outdated browser host: {error}"));
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let status = jcode_env::command("pkill")
            .arg("-f")
            .arg(host)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Err(e) = status {
            crate::logging::warn(&format!("failed to stop old bridge hosts: {e}"));
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        // Windows locks running executables, so the replaced host only takes
        // effect after the browser restarts it.
        let _windows_keeps_old_host = host;
    }
}

/// Throttled update before a browser action. Returns a note for the agent
/// when an update was installed, after giving the extension time to reconnect.
pub async fn auto_update_before_action(kind: BrowserKind) -> Option<String> {
    match update_bridge_if_newer(kind, false).await {
        Ok(update) => {
            let note = update.describe()?;
            wait_for_bridge(kind, 10).await;
            Some(note)
        }
        Err(e) => {
            crate::logging::warn(&format!("browser bridge update check failed: {e}"));
            None
        }
    }
}

/// Download every bridge asset `kind` needs from `release_info` (a GitHub
/// release JSON) and record its tag as the installed version.
pub(super) async fn download_bridge_release(
    release_info: &serde_json::Value,
    kind: BrowserKind,
) -> Result<()> {
    let asset_name = get_platform_asset_name();
    let client = jcode_provider_core::shared_http_client();

    let assets = release_info["assets"]
        .as_array()
        .context("No assets in release")?;

    // Find the browser CLI binary
    let browser_asset = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(&asset_name))
        .context(format!("No asset found for platform: {}", asset_name))?;

    let download_url = browser_asset["browser_download_url"]
        .as_str()
        .context("No download URL")?;

    let find_asset = |pred: &dyn Fn(&str) -> bool| {
        assets
            .iter()
            .find(|a| a["name"].as_str().is_some_and(pred))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(str::to_string)
    };
    let xpi_url = find_asset(&|n| n.ends_with(".xpi"));
    let chromium_url =
        find_asset(&|n| n.starts_with("browser-agent-bridge-chrome") && n.ends_with(".zip"));
    let safari_url =
        find_asset(&|n| n.starts_with("browser-agent-bridge-safari") && n.ends_with(".zip"));
    let needed = match kind.family() {
        BrowserFamily::Gecko => xpi_url
            .as_ref()
            .map(|_| ())
            .context("No XPI asset found in release"),
        BrowserFamily::Chromium => chromium_url
            .as_ref()
            .map(|_| ())
            .context("No Chromium extension package found in the latest bridge release"),
        BrowserFamily::Safari => safari_url
            .as_ref()
            .map(|_| ())
            .context("No Safari extension package found in the latest bridge release"),
    };
    needed?;

    // Find the host binary
    let host_asset_name = get_host_asset_name();
    let host_asset = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(&host_asset_name))
        .with_context(|| {
            let available = assets
                .iter()
                .filter_map(|a| a["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "No native host asset found for platform: {}. Expected release asset '{}' alongside '{}'. Available assets: {}",
                std::env::consts::OS,
                host_asset_name,
                asset_name,
                available
            )
        })?;

    // Download browser CLI
    let browser_bytes = client
        .get(download_url)
        .send()
        .await?
        .bytes()
        .await
        .context("Failed to download browser binary")?;

    let bin_path = browser_binary_path();
    write_file_atomically(&bin_path, &browser_bytes, true)?;

    // Download the extension package(s). The XPI is always fetched when
    // available so switching back to Firefox needs no extra download.
    if let Some(url) = &xpi_url {
        let bytes = client
            .get(url)
            .send()
            .await?
            .bytes()
            .await
            .context("Failed to download XPI")?;
        write_file_atomically(&xpi_path(), &bytes, false)?;
    }
    match kind.family() {
        BrowserFamily::Chromium => {
            let url = chromium_url
                .as_deref()
                .context("No Chromium extension package")?;
            let bytes = client
                .get(url)
                .send()
                .await?
                .bytes()
                .await
                .context("Failed to download Chromium extension")?;
            replace_dir_with_zip(&chromium_extension_dir(), &bytes, true)?;
        }
        BrowserFamily::Safari => {
            let url = safari_url
                .as_deref()
                .context("No Safari extension package")?;
            let bytes = client
                .get(url)
                .send()
                .await?
                .bytes()
                .await
                .context("Failed to download Safari extension")?;
            replace_dir_with_zip(&safari_extension_dir(), &bytes, false)?;
        }
        BrowserFamily::Gecko => {}
    }

    // Download host binary
    let host_url = host_asset["browser_download_url"]
        .as_str()
        .context("No host download URL")?;
    let host_bytes = client
        .get(host_url)
        .send()
        .await?
        .bytes()
        .await
        .context("Failed to download host binary")?;

    let host_path = host_binary_path();
    write_file_atomically(&host_path, &host_bytes, true)?;

    if let Some(tag) = release_info["tag_name"].as_str() {
        record_installed_version(tag);
    }
    Ok(())
}
