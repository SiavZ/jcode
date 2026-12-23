// Purpose: Detect running browsers, launch a selected target and initiate family-specific extension installation.
// Invariants: Respect automatic launch controls and confirm readiness again after startup before reporting the result.
// Outbound module/file tree:
// crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: OS browser launchers [runtime]
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/setup.rs
// └── crates/jcode-base/src/browser_tests/launch.rs
use super::*;

/// Whether a Firefox process appears to be running on this machine.
pub fn is_firefox_running() -> bool {
    is_browser_running(BrowserKind::Firefox)
}

/// Whether the target browser (see `detect_target_browser`) is running.
pub fn is_target_browser_running() -> bool {
    is_browser_running(detect_target_browser().kind)
}

/// Whether a process of `kind` appears to be running on this machine.
///
/// A bridge that once completed setup but stopped responding usually means
/// the browser is simply closed, not that the install broke. Callers use this
/// to launch the browser instead of re-running one-time setup.
pub fn is_browser_running(kind: BrowserKind) -> bool {
    let names = kind.process_names();
    if names.is_empty() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return false;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if let Ok(pid) = name.parse::<u32>()
                && linux_browser_process_matches(kind, pid)
            {
                return true;
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        names.iter().any(|name| {
            jcode_env::command("pgrep")
                .args(["-ix", name])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    }
    #[cfg(target_os = "windows")]
    {
        names.iter().any(|image| {
            jcode_env::command("tasklist")
                .args(["/FI", &format!("IMAGENAME eq {}", image), "/NH"])
                .output()
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .to_ascii_lowercase()
                        .contains(&image.to_ascii_lowercase())
                })
                .unwrap_or(false)
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
pub(super) fn linux_browser_process_matches(kind: BrowserKind, pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .is_ok_and(|comm| kind.process_names().contains(&comm.trim()))
        // Exited browsers can remain in /proc until their parent reaps them.
        // Counting one as running skips normal launch and falls into repair.
        && platform::is_process_running(pid)
}

/// Launch a browser detached, optionally opening `url`. Returns whether a
/// launch was started (not whether the browser finished starting).
pub(super) fn launch_browser_detached(kind: BrowserKind, url: Option<&str>) -> bool {
    #[cfg(target_os = "linux")]
    {
        for candidate in kind.linux_commands() {
            let mut cmd = jcode_env::command(candidate[0]);
            cmd.args(&candidate[1..]);
            if let Some(url) = url {
                cmd.arg(url);
            }
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            if let Ok(child) = crate::platform::spawn_detached(&mut cmd) {
                crate::platform::reap_detached(child);
                return true;
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        for selector in [
            ["-a", kind.macos_app_name()],
            ["-b", kind.macos_bundle_id()],
        ] {
            let mut cmd = jcode_env::command("open");
            cmd.args(selector);
            if let Some(url) = url {
                cmd.arg(url);
            }
            let launched = cmd
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if launched {
                return true;
            }
        }
        false
    }
    #[cfg(target_os = "windows")]
    {
        let target = kind.windows_start_target();
        if target.is_empty() {
            return false;
        }
        let mut cmd = jcode_env::command("cmd");
        cmd.args(["/C", "start", "", target]);
        if let Some(url) = url {
            cmd.arg(url);
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Ok(child) = crate::platform::spawn_detached(&mut cmd) {
            crate::platform::reap_detached(child);
            return true;
        }
        false
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (kind, url);
        false
    }
}

/// Whether a silent bridge should be revived by launching Firefox rather than
/// by re-running setup: the binaries are installed, the bridge is not
/// responding, and no Firefox process is running.
pub fn should_attempt_firefox_launch(status: &BrowserStatus, firefox_running: bool) -> bool {
    !status.ready && status.binary_installed && !status.responding && !firefox_running
}

/// Whether automatic browser launching is disabled via environment.
///
/// Set `JCODE_BROWSER_AUTOLAUNCH=0` to keep jcode from starting the browser on
/// its own. Tests also use this to stay hermetic.
pub fn firefox_autolaunch_disabled() -> bool {
    matches!(
        jcode_env::var("JCODE_BROWSER_AUTOLAUNCH").as_deref(),
        Ok("0") | Ok("false") | Ok("off") | Ok("no")
    )
}

/// If the bridge is installed but silent because Firefox is not running,
/// launch Firefox, wait briefly for the bridge to reconnect, and return the
/// refreshed status. Kept for callers that predate multi-browser support.
pub async fn try_launch_firefox_for_bridge(
    status: &BrowserStatus,
) -> Result<Option<BrowserStatus>> {
    try_launch_browser_for_bridge_with(status, BrowserKind::Firefox).await
}

/// Launch the detected target browser when the bridge is silent because it
/// is closed. Returns `Ok(None)` when no launch was attempted.
pub async fn try_launch_browser_for_bridge(
    status: &BrowserStatus,
) -> Result<Option<BrowserStatus>> {
    try_launch_browser_for_bridge_with(status, detect_target_browser().kind).await
}

pub async fn try_launch_browser_for_bridge_with(
    status: &BrowserStatus,
    kind: BrowserKind,
) -> Result<Option<BrowserStatus>> {
    if firefox_autolaunch_disabled() {
        return Ok(None);
    }
    if kind.family() == BrowserFamily::Safari && status.binary_installed && !status.responding {
        // Safari's extension connects to a relay host that jcode must run.
        let _ = ensure_relay_host_running();
    }
    if !should_attempt_firefox_launch(status, is_browser_running(kind)) {
        return Ok(None);
    }
    if !launch_browser_detached(kind, None) {
        return Ok(None);
    }
    let _ = wait_for_ping(kind, 30).await;
    let target = BrowserDetection {
        kind,
        source: browser_detect::DetectionSource::Requested,
        system_default: None,
    };
    let mut refreshed = ensure_browser_ready_noninteractive_for(&target).await?;
    refreshed.detected_via = status.detected_via;
    Ok(Some(refreshed))
}

pub(super) async fn install_extension() -> Result<String> {
    let xpi = xpi_path();
    let mut msg = String::new();

    if !xpi.exists() {
        return Err(anyhow::anyhow!("XPI file not found at {}", xpi.display()));
    }

    // Try to open Firefox with the XPI to trigger install prompt
    let xpi_url = url::Url::from_file_path(&xpi)
        .map_err(|_| anyhow::anyhow!("Could not convert XPI path to file URL: {}", xpi.display()))?
        .to_string();

    // A generic file opener may reveal the XPI in a file manager (or open it
    // with another browser). Use the same Firefox-specific launcher as normal
    // cold startup, including its ESR/Flatpak and platform-specific fallbacks.
    anyhow::ensure!(
        launch_browser_detached(BrowserKind::Firefox, Some(&xpi_url)),
        "Could not launch Firefox to install the extension"
    );

    msg.push_str("       Opened Firefox with extension install prompt.\n");
    msg.push_str("       Click \"Add\" when prompted to install the extension.\n");

    Ok(msg)
}

pub(super) async fn install_extension_for(kind: BrowserKind) -> Result<String> {
    match kind.family() {
        BrowserFamily::Gecko => install_extension().await,
        BrowserFamily::Chromium => install_chromium_extension(kind),
        BrowserFamily::Safari => install_safari_extension().await,
    }
}

/// Chromium browsers cannot install an extension from the command line, so
/// open the extensions page and walk the user through "Load unpacked". The
/// extension directory is stable, so later updates only need a reload.
fn install_chromium_extension(kind: BrowserKind) -> Result<String> {
    let dir = chromium_extension_dir();
    anyhow::ensure!(
        dir.join("manifest.json").exists(),
        "Chromium extension not found at {}",
        dir.display()
    );
    let opened = launch_browser_detached(kind, Some(kind.extensions_page()));
    let mut msg = String::new();
    if opened {
        msg.push_str(&format!(
            "       Opened {} at {}.\n",
            kind.display_name(),
            kind.extensions_page()
        ));
    } else {
        msg.push_str(&format!(
            "       Open {} in {}.\n",
            kind.extensions_page(),
            kind.display_name()
        ));
    }
    msg.push_str("       1. Turn on \"Developer mode\" (top right).\n");
    msg.push_str("       2. Click \"Load unpacked\" and choose this folder:\n");
    msg.push_str(&format!("          {}\n", dir.display()));
    msg.push_str(&format!(
        "       If the extension is already listed, click its reload button instead. Its ID should be {}.\n",
        CHROMIUM_EXTENSION_ID
    ));
    Ok(msg)
}

/// Safari only loads web extensions shipped inside a macOS app. Build one with
/// Xcode's converter, open it so Safari registers the extension, and start the
/// relay host the extension talks to.
async fn install_safari_extension() -> Result<String> {
    #[cfg(not(target_os = "macos"))]
    {
        anyhow::bail!("Safari is only available on macOS")
    }
    #[cfg(target_os = "macos")]
    {
        let ext = safari_extension_dir();
        anyhow::ensure!(
            ext.join("manifest.json").exists(),
            "Safari extension not found at {}",
            ext.display()
        );
        let has_xcode = jcode_env::tokio_command("xcrun")
            .args(["--find", "safari-web-extension-converter"])
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        anyhow::ensure!(
            has_xcode,
            "Xcode is required to package Safari extensions. Install Xcode from the App Store, run `xcode-select --install`, then re-run `jcode browser setup safari`."
        );
        let project = safari_app_project_dir();
        if project.exists() {
            std::fs::remove_dir_all(&project)?;
        }
        let convert = jcode_env::tokio_command("xcrun")
            .arg("safari-web-extension-converter")
            .arg(&ext)
            .arg("--project-location")
            .arg(&project)
            .args([
                "--app-name",
                "Browser Agent Bridge",
                "--bundle-identifier",
                "io.github.1jehuang.browser-agent-bridge",
                "--swift",
                "--macos-only",
                "--no-open",
                "--no-prompt",
                "--force",
            ])
            .output()
            .await
            .context("Failed to run safari-web-extension-converter")?;
        anyhow::ensure!(
            convert.status.success(),
            "safari-web-extension-converter failed: {}",
            String::from_utf8_lossy(&convert.stderr).trim()
        );
        let xcodeproj = std::fs::read_dir(&project)?
            .flatten()
            .map(|e| e.path())
            .chain(
                std::fs::read_dir(project.join("Browser Agent Bridge"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            )
            .find(|p| p.extension().is_some_and(|e| e == "xcodeproj"))
            .context("Converted Xcode project not found")?;
        let derived = project.join("build");
        let build = jcode_env::tokio_command("xcodebuild")
            .arg("-project")
            .arg(&xcodeproj)
            .args(["-configuration", "Release", "-derivedDataPath"])
            .arg(&derived)
            .args(["CODE_SIGN_IDENTITY=-", "CODE_SIGNING_REQUIRED=NO", "build"])
            .output()
            .await
            .context("Failed to run xcodebuild")?;
        anyhow::ensure!(
            build.status.success(),
            "xcodebuild failed: {}",
            String::from_utf8_lossy(&build.stdout)
                .lines()
                .rev()
                .take(15)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        );
        let app = derived
            .join("Build/Products/Release")
            .join("Browser Agent Bridge.app");
        anyhow::ensure!(app.exists(), "Built app not found at {}", app.display());
        let _ = jcode_env::tokio_command("open").arg(&app).status().await;
        ensure_relay_host_running().ok();
        let mut msg = String::new();
        msg.push_str(&format!("       Built and opened {}.\n", app.display()));
        msg.push_str("       In Safari: Settings > Advanced > enable \"Show features for web developers\",\n");
        msg.push_str(
            "       then Develop > \"Allow Unsigned Extensions\" (resets when Safari quits),\n",
        );
        msg.push_str("       then Settings > Extensions > enable \"Browser Agent Bridge\" and allow it on all websites.\n");
        Ok(msg)
    }
}
