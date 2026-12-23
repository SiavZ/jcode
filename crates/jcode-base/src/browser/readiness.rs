// Purpose: Query bridge identity and capabilities and wait for an exact browser response.
// Invariants: Probe only matching targets, distinguish unavailable evidence from unsupported actions and avoid page mutations.
// Outbound module/file tree:
// crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// ├── crates/jcode-base/src/browser_tests/probes.rs
// └── crates/jcode-base/src/browser_update.rs
use super::*;

/// How long to wait for the browser CLI before declaring the bridge dead.
///
/// The CLI round-trips to the Firefox extension over `ws://127.0.0.1:8766`. If
/// the extension is missing, disabled, or Firefox is closed, nothing ever
/// answers and an unbounded `.output().await` hangs `browser status` and
/// `browser setup` for minutes. See #602.
const BRIDGE_PING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

async fn check_browser_ping(kind: BrowserKind) -> Result<bool> {
    Ok(bridge_ping_info(kind)
        .await?
        .as_ref()
        .is_some_and(|info| ping_matches(info, kind)))
}

/// Ping the bridge and return the extension's reply (which names the browser
/// and transport on bridge v0.10+), or `None` if nothing answered.
pub(super) async fn bridge_ping_info(kind: BrowserKind) -> Result<Option<serde_json::Value>> {
    let endpoint = attested_native_host_endpoint(kind);
    bridge_ping_info_at_endpoint(kind, endpoint.as_ref()).await
}

async fn bridge_ping_info_at_endpoint(
    kind: BrowserKind,
    endpoint: Option<&NativeHostEndpoint>,
) -> Result<Option<serde_json::Value>> {
    let bin = browser_binary_path();
    if !bin.exists() {
        return Ok(None);
    }

    match run_browser_cli_capped_with_endpoint(
        &bin,
        &["ping"],
        BRIDGE_PING_TIMEOUT,
        Some(kind),
        endpoint,
    )
    .await?
    {
        Some(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let Ok(info) = serde_json::from_str::<serde_json::Value>(stdout.trim()) else {
                crate::logging::warn(&format!(
                    "browser ping invalid JSON: requested={kind:?} endpoint={:?} stdout_bytes={}",
                    endpoint_probe_identity(endpoint),
                    output.stdout.len()
                ));
                return Ok(None);
            };
            if info["pong"].as_bool() != Some(true) {
                crate::logging::warn(&format!(
                    "browser ping omitted true pong: requested={kind:?} endpoint={:?} stdout_bytes={}",
                    endpoint_probe_identity(endpoint),
                    output.stdout.len()
                ));
                return Ok(None);
            }
            let after = endpoint.and_then(|endpoint| reattest_captured_endpoint(kind, endpoint));
            if endpoint.is_some() && after.as_ref() != endpoint {
                browser_diagnostic(format!(
                    "browser ping endpoint changed: requested={kind:?} before={:?} after={:?}",
                    endpoint_probe_identity(endpoint),
                    endpoint_probe_identity(after.as_ref())
                ));
                return Ok(None);
            }
            #[cfg(target_os = "macos")]
            let info = {
                let mut info = info;
                accept_attested_browser_ping(&mut info, kind, endpoint, after.as_ref());
                info
            };
            Ok(Some(info))
        }
        Some(output) => {
            crate::logging::warn(&format!(
                "browser ping failed: requested={kind:?} endpoint={:?} {}",
                endpoint_probe_identity(endpoint),
                safe_probe_output_summary(&output)
            ));
            Ok(None)
        }
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BridgeActionSupport {
    Supported,
    Unsupported,
    Unavailable,
}

pub(super) fn bridge_capabilities_from_probes(
    probes: &[(&str, BridgeActionSupport)],
) -> Option<Vec<String>> {
    if probes
        .iter()
        .any(|(_, support)| *support == BridgeActionSupport::Unavailable)
    {
        return None;
    }
    Some(
        probes
            .iter()
            .filter(|(_, support)| *support == BridgeActionSupport::Unsupported)
            .map(|(action, _)| (*action).to_string())
            .collect(),
    )
}

async fn probe_bridge_action_support(
    action: &str,
    params_json: &str,
    kind: BrowserKind,
    endpoint: Option<&NativeHostEndpoint>,
) -> Result<BridgeActionSupport> {
    let bin = browser_binary_path();
    if !bin.exists() {
        return Ok(BridgeActionSupport::Unavailable);
    }

    if let Some(captured) = endpoint {
        let after = reattest_captured_endpoint(kind, captured);
        if after.as_ref() != endpoint {
            browser_diagnostic(format!(
                "capability_endpoint_changed action={action} browser={kind:?} before={:?} after={:?}",
                endpoint_probe_identity(endpoint),
                endpoint_probe_identity(after.as_ref())
            ));
            return Ok(BridgeActionSupport::Unavailable);
        }
    }
    let Some(output) = run_browser_cli_capped_with_endpoint(
        &bin,
        &[action, params_json],
        BRIDGE_PING_TIMEOUT,
        Some(kind),
        endpoint,
    )
    .await?
    else {
        // A dead bridge cannot tell us whether the action exists. Report
        // transport unavailability, not an unsupported extension action.
        return Ok(BridgeActionSupport::Unavailable);
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = if stderr.trim().is_empty() {
        stdout.trim().to_string()
    } else if stdout.trim().is_empty() {
        stderr.trim().to_string()
    } else {
        format!("{}\n{}", stderr.trim(), stdout.trim())
    };

    let unsupported = combined.contains(&format!("Unknown action: {}", action));
    if unsupported {
        browser_diagnostic(format!(
            "capability_unknown_action action={action} browser={kind:?} {}",
            safe_probe_output_summary(&output)
        ));
    }
    Ok(if unsupported {
        BridgeActionSupport::Unsupported
    } else {
        BridgeActionSupport::Supported
    })
}

/// Oldest extension release that implements every required action.
const MIN_PROBE_FREE_EXTENSION: (u64, u64, u64) = (0, 10, 0);

/// Whether the ping came from an extension new enough to support every
/// required action. Extensions report `extensionVersion` since 0.10, so for
/// them the per-action probes are skipped. Those probes ran inside the user's
/// focused tab before every browser action and could each wait out the 10s
/// bridge timeout on a page whose content script was still loading.
pub(super) fn ping_reports_current_extension(info: &serde_json::Value) -> bool {
    info.get("extensionVersion")
        .and_then(|v| v.as_str())
        .and_then(parse_version)
        .is_some_and(|v| v >= MIN_PROBE_FREE_EXTENSION)
}

async fn probe_bridge_missing_actions(
    kind: BrowserKind,
    endpoint: Option<&NativeHostEndpoint>,
) -> Result<Option<Vec<String>>> {
    let mut probes = Vec::new();
    for (action, params_json) in REQUIRED_BRIDGE_ACTION_PROBES {
        let support = probe_bridge_action_support(action, params_json, kind, endpoint).await?;
        if support == BridgeActionSupport::Unavailable {
            return Ok(None);
        }
        probes.push((*action, support));
    }
    Ok(bridge_capabilities_from_probes(&probes))
}

pub async fn inspect_browser_status() -> Result<BrowserStatus> {
    inspect_browser_status_for(&detect_target_browser()).await
}

pub async fn inspect_browser_status_for(target: &BrowserDetection) -> Result<BrowserStatus> {
    if target.kind == BrowserKind::Safari {
        let result = crate::browser_safari::status().await?;
        let ready = result["ready"].as_bool() == Some(true);
        return Ok(BrowserStatus {
            backend: "safari_applescript",
            browser: "safari",
            detected_via: target.source.describe(),
            connected_browser: ready.then(|| "safari".to_string()),
            setup_complete: ready,
            binary_installed: BrowserKind::Safari.is_installed(),
            responding: ready,
            compatible: ready,
            missing_actions: Vec::new(),
            ready,
        });
    }
    let binary_installed = browser_binary_path().exists();
    let setup_complete = is_setup_complete();
    let endpoint = attested_native_host_endpoint(target.kind);
    let ping = if binary_installed {
        bridge_ping_info_at_endpoint(target.kind, endpoint.as_ref())
            .await
            .unwrap_or(None)
    } else {
        None
    };
    let connected_browser = ping.as_ref().map(|info| {
        info.get("browser")
            .and_then(|b| b.as_str())
            .unwrap_or("unknown")
            .to_string()
    });
    let identity_matches = ping
        .as_ref()
        .is_some_and(|info| ping_matches(info, target.kind));
    let capabilities =
        if identity_matches && !ping.as_ref().is_some_and(ping_reports_current_extension) {
            probe_bridge_missing_actions(target.kind, endpoint.as_ref())
                .await
                .unwrap_or(None)
        } else {
            Some(Vec::new())
        };
    let responding = ping.is_some() && capabilities.is_some();
    let capability_available = capabilities.is_some();
    let missing_actions = capabilities.unwrap_or_default();
    let compatible = identity_matches && capability_available && missing_actions.is_empty();
    let ready = responding && compatible;

    Ok(BrowserStatus {
        backend: "firefox_agent_bridge",
        browser: target.kind.id(),
        detected_via: target.source.describe(),
        connected_browser,
        setup_complete,
        binary_installed,
        responding,
        compatible,
        missing_actions,
        ready,
    })
}

pub async fn ensure_browser_ready_noninteractive() -> Result<BrowserStatus> {
    ensure_browser_ready_noninteractive_for(&detect_target_browser()).await
}

pub async fn ensure_browser_ready_noninteractive_for(
    target: &BrowserDetection,
) -> Result<BrowserStatus> {
    let mut status = inspect_browser_status_for(target).await?;
    if target.kind != BrowserKind::Safari && status.ready && !status.setup_complete {
        mark_setup_complete().ok();
        status.setup_complete = is_setup_complete();
    }
    Ok(status)
}

/// Wait up to `timeout_secs` for `kind`'s bridge to answer a ping.
pub async fn wait_for_bridge(kind: BrowserKind, timeout_secs: u64) -> bool {
    matches!(wait_for_ping(kind, timeout_secs).await, Ok(true))
}

pub(super) async fn wait_for_ping(kind: BrowserKind, timeout_secs: u64) -> Result<bool> {
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(timeout_secs);

    while start.elapsed() < timeout {
        if let Ok(true) = check_browser_ping(kind).await {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }

    Ok(false)
}

pub(super) async fn wait_for_ready_for(
    target: &BrowserDetection,
    timeout_secs: u64,
) -> Result<bool> {
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(timeout_secs);

    while start.elapsed() < timeout {
        if let Ok(status) = ensure_browser_ready_noninteractive_for(target).await
            && status.ready
            && connected_matches(&status, target.kind)
        {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }

    Ok(false)
}
