// Purpose: Coordinate bridge updates, native host registration, extension setup and readiness checks.
// Invariants: Save a successful selection only after target verification and allow reinstall when a previous marker is stale.
// Outbound module/file tree:
// crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_chromium_diag.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-base/src/browser.rs
// └── crates/jcode-base/src/browser_tests/launch.rs
use super::*;

pub async fn ensure_browser_setup() -> Result<String> {
    ensure_browser_setup_for(detect_target_browser()).await
}

pub async fn ensure_browser_setup_for(target: BrowserDetection) -> Result<String> {
    if target.kind == BrowserKind::Safari {
        let result = crate::browser_safari::setup().await?;
        if result["ready"].as_bool() == Some(true) {
            save_browser_preference(BrowserKind::Safari);
        }
        return Ok(serde_json::to_string_pretty(&result)?);
    }
    let kind = target.kind;
    let name = kind.display_name();
    let mut log = String::new();

    std::fs::create_dir_all(browser_dir())?;
    log.push_str(&format!(
        "Target browser: {} ({}).\n",
        name,
        target.source.describe()
    ));
    if target.source != browser_detect::DetectionSource::Requested
        && target.source != browser_detect::DetectionSource::EnvOverride
    {
        log.push_str(
            "Override with `jcode browser setup <firefox|chrome|edge|brave|opera|chromium|safari>` or JCODE_BROWSER.\n",
        );
    }

    if kind.family() == BrowserFamily::Chromium
        && extension_package_present(kind)
        && repair_chromium_browser_identity(&chromium_extension_dir())?
    {
        log.push_str("Repaired Chromium bridge browser detection for Opera. Reload Browser Agent Bridge in each browser using this unpacked extension, then re-check status.\n");
    }

    match update_bridge_if_newer(kind, true).await {
        Ok(update) => {
            if let Some(note) = update.describe() {
                log.push_str(&format!("{note}\n"));
                // Let the extension reconnect to the restarted host.
                wait_for_bridge(kind, 10).await;
            }
        }
        Err(e) => log.push_str(&format!("Bridge update check failed: {e}\n")),
    }

    let initial_status = inspect_browser_status_for(&target).await?;
    if initial_status.ready {
        install_native_host_manifest_for(kind)?;
        mark_setup_complete_for(kind).ok();
        log.push_str("Browser bridge is already set up and responding.\n");
        log.push_str("No setup action was needed.\n");
        return Ok(log);
    }
    if initial_status.responding && !connected_matches(&initial_status, kind) {
        log.push_str(&format!(
            "The bridge replied as {}, not {}. It will not be used for this target. Continuing setup for {}.\n",
            initial_status.connected_browser.as_deref().unwrap_or("another browser"),
            name,
            name
        ));
    }

    // A silent bridge with installed binaries usually just means the browser is
    // closed. That is not an install problem, so launch it and re-check
    // before running any repair or reopening the extension installer.
    let initial_status = match try_launch_browser_for_bridge_with(&initial_status, kind).await? {
        Some(refreshed) if refreshed.ready => {
            log.push_str(&format!(
                "{} was not running, so it was launched and the browser bridge reconnected.\n",
                name
            ));
            log.push_str("No setup action was needed.\n");
            mark_setup_complete_for(kind).ok();
            return Ok(log);
        }
        Some(refreshed) => {
            log.push_str(&format!(
                "{} was not running; launched it, but the bridge did not reconnect yet. Continuing with setup checks...\n",
                name
            ));
            refreshed
        }
        None => initial_status,
    };

    let outdated = initial_status.responding
        && connected_matches(&initial_status, kind)
        && !initial_status.compatible;
    if outdated {
        log.push_str(&format!(
            "Browser bridge is connected, but the live {} extension is out of date for this jcode build. Attempting repair steps...\n",
            name
        ));
        if !initial_status.missing_actions.is_empty() {
            log.push_str(&format!(
                "Missing actions: {}\n",
                initial_status.missing_actions.join(", ")
            ));
        }
    } else if initial_status.binary_installed {
        log.push_str(
            "Browser bridge is installed but not fully ready. Attempting repair steps...\n",
        );
    } else {
        log.push_str("Browser bridge is not installed yet. Starting setup...\n");
    }

    // Step 1: Check/download browser bridge assets
    if !browser_binary_path().exists()
        || !host_binary_path().exists()
        || !extension_package_present(kind)
        || outdated
    {
        log.push_str("[1/3] Downloading browser bridge assets... ");
        match download_browser_binary_for(kind).await {
            Ok(()) => log.push_str("done\n"),
            Err(e) => {
                log.push_str(&format!("failed: {}\n", e));
                return Ok(log);
            }
        }
    } else {
        log.push_str("[1/3] Browser CLI... already installed\n");
    }

    // Step 2: Native messaging host (or relay host for Safari)
    if kind.family() == BrowserFamily::Safari {
        log.push_str("[2/3] Bridge relay host... ");
        match ensure_relay_host_running() {
            Ok(true) => log.push_str("started\n"),
            Ok(false) => log.push_str("already running\n"),
            Err(e) => log.push_str(&format!("failed: {}\n", e)),
        }
    } else {
        log.push_str("[2/3] Native messaging host... ");
        match install_native_host_manifest_for(kind) {
            Ok(true) => log.push_str("installed\n"),
            Ok(false) => log.push_str("already configured\n"),
            Err(e) => {
                log.push_str(&format!("failed: {}\n", e));
                log.push_str("       You may need to run setup manually.\n");
            }
        }
    }

    // Step 3: Check extension connectivity
    log.push_str(&format!("[3/3] Checking {} extension... ", name));
    let connected = bridge_ping_info(kind)
        .await
        .ok()
        .flatten()
        .is_some_and(|info| ping_matches(&info, kind));
    if connected && !outdated {
        log.push_str("connected!\n");
        mark_setup_complete_for(kind).ok();
    } else {
        if connected {
            log.push_str("connected, but out of date\n");
        } else {
            log.push_str("not connected\n");
        }
        if outdated
            || should_prompt_extension_install(&initial_status)
            || !connected_matches(&initial_status, kind)
        {
            match install_extension_for(kind).await {
                Ok(msg) => {
                    log.push_str(&msg);
                    log.push_str("       Waiting for the extension to connect... ");
                    let wait_secs = if kind.family() == BrowserFamily::Gecko {
                        15
                    } else {
                        90
                    };
                    match wait_for_ready_for(&target, wait_secs).await {
                        Ok(true) => {
                            log.push_str("ready!\n");
                            mark_setup_complete_for(kind).ok();
                        }
                        Ok(false) => {
                            log.push_str("timed out\n");
                            log.push_str(&format!(
                                "       Finish the steps above, then re-run `jcode browser setup {}`.\n",
                                kind.id()
                            ));
                        }
                        Err(e) => log.push_str(&format!("error: {}\n", e)),
                    }
                }
                Err(e) => {
                    log.push_str(&format!(
                        "       Could not install the extension automatically: {}\n",
                        e
                    ));
                    log.push_str(&manual_install_hint(kind));
                }
            }
        } else {
            log.push_str(
                "       Existing browser setup was already completed, so setup will not reopen the extension installer.\n",
            );
            log.push_str(&format!(
                "       Make sure {} is running with the Browser Agent Bridge extension enabled, then re-run `jcode browser status`.\n",
                name
            ));
        }
    }

    let final_status = inspect_browser_status_for(&target).await?;
    if final_status.ready {
        log.push_str("\nSetup complete. Browser bridge is ready.\n");
    } else if final_status.responding && !final_status.compatible {
        log.push_str(&format!("\nSetup is not complete yet. The {} extension is connected, but it is still missing required actions for this jcode build.\n", name));
        if !final_status.missing_actions.is_empty() {
            log.push_str(&format!(
                "Missing actions: {}\n",
                final_status.missing_actions.join(", ")
            ));
        }
        log.push_str(&format!(
            "Use `jcode browser status` to verify readiness after updating the extension in {}.\n",
            name
        ));
    } else if final_status.binary_installed {
        log.push_str(&format!("\nSetup is not complete yet. Browser bridge binaries are installed, but the {} extension/bridge is not responding.\n", name));
        if let Some(diagnosis) = diagnose_silent_chromium_bridge(kind) {
            log.push_str(&diagnosis);
            log.push('\n');
        }
        log.push_str(
            "Use `jcode browser status` to re-check readiness after any manual browser step.\n",
        );
    } else {
        log.push_str("\nSetup is not complete yet. Browser bridge binary is still missing.\n");
    }

    Ok(log)
}

fn manual_install_hint(kind: BrowserKind) -> String {
    match kind.family() {
        BrowserFamily::Gecko => format!(
            "       Manually install: Firefox > about:addons > Install from file > {}\n",
            xpi_path().display()
        ),
        BrowserFamily::Chromium => format!(
            "       Manually install: open {} > enable Developer mode > Load unpacked > {}\n",
            kind.extensions_page(),
            chromium_extension_dir().display()
        ),
        BrowserFamily::Safari => format!(
            "       Manually install: on a Mac with Xcode, convert {} with `xcrun safari-web-extension-converter`, build and open the app, then enable it in Safari > Settings > Extensions.\n",
            safari_extension_dir().display()
        ),
    }
}

fn extension_package_present(kind: BrowserKind) -> bool {
    match kind.family() {
        BrowserFamily::Gecko => xpi_path().exists(),
        BrowserFamily::Chromium => chromium_extension_dir().join("manifest.json").exists(),
        BrowserFamily::Safari => safari_extension_dir().join("manifest.json").exists(),
    }
}

async fn download_browser_binary_for(kind: BrowserKind) -> Result<()> {
    let release = browser_update::fetch_latest_release().await?;
    browser_update::download_bridge_release(&release, kind).await
}

/// Whether `browser setup` should offer to (re)install the bridge extension.
///
/// Keying only off the persistent `.setup-complete` marker meant that once a
/// past setup succeeded, setup could never recover if the extension later
/// vanished from the live Firefox profile: it just printed "already completed".
/// Also re-prompt when the binary is installed but the bridge is not
/// responding, which is the only signal that a previously-working setup lost
/// its extension. A healthy responding bridge stays inert. See #602.
pub(super) fn should_prompt_extension_install(status: &BrowserStatus) -> bool {
    if !status.setup_complete {
        return true;
    }
    status.binary_installed && !status.responding
}

pub async fn run_setup_command() -> Result<()> {
    run_setup_command_for(None).await
}

pub async fn run_setup_command_for(requested: Option<&str>) -> Result<()> {
    let target = resolve_target_browser(requested)?;
    println!("Browser Automation Setup");
    println!("========================\n");
    if target.kind == BrowserKind::Safari {
        println!("Backend: safari_applescript\n");
    } else {
        println!("Backend: Browser Agent Bridge\n");
    }

    let log = ensure_browser_setup_for(target).await?;
    println!("{}", log.trim_end());
    Ok(())
}
