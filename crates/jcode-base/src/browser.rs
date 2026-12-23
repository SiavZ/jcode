// Purpose: Resolve the requested browser, manage bridge paths and setup markers and start the Safari relay.
// Invariants: Reject unsupported explicit targets, compare exact browser identities and bound diagnostic child processes.
// Outbound module/file tree:
// crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser_chromium_diag.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: Browser Agent Bridge host [runtime]
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser_chromium_diag.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// ├── crates/jcode-base/src/browser_tests/probes.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/session.rs
// ├── crates/jcode-companion/src/server.rs
// └── src/cli/commands/browser.rs
use anyhow::{Context, Result};
use std::path::PathBuf;

use crate::browser_detect::{self, BrowserDetection, BrowserFamily, BrowserKind};
use crate::{platform, storage};

const GITHUB_API_LATEST: &str =
    "https://api.github.com/repos/1jehuang/firefox-agent-bridge/releases/latest";

const NATIVE_HOST_NAME: &str = "firefox_agent_bridge";
const EXTENSION_ID_LISTED: &str = "browser-agent-bridge@1jehuang.github.io";
const EXTENSION_ID_LOCAL: &str = "firefox-agent-bridge@local";
// Published bridge v0.10.1 checks Chrome before recognizing Opera's OPR token.
// Only this known detector (or our exact repaired form) may be rewritten.
const LEGACY_CHROMIUM_BROWSER_DETECTOR: &str = r#"function detectBrowserName() {
  if (IS_GECKO) return "firefox";
  const ua = (typeof navigator !== "undefined" && navigator.userAgent) || "";
  if (/Edg\//.test(ua)) return "edge";
  if (navigator.brave) return "brave";
  if (/Chrome\//.test(ua)) return "chrome";
  if (/Safari\//.test(ua)) return "safari";
  return "unknown";
}"#;
/// Stable ID of the unpacked Chromium extension (derived from the public key
/// embedded in its manifest by the bridge's build-extensions.py).
pub const CHROMIUM_EXTENSION_ID: &str = "ijifgeepmnbalajhfjnpbnobfobflfkk";
/// TCP port the Safari relay host accepts the extension on (`FAB_RELAY_PORT`).
const BRIDGE_RELAY_PORT: u16 = 8767;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserStatus {
    pub backend: &'static str,
    /// Browser jcode targets for setup and launch (see `browser_detect`).
    pub browser: &'static str,
    /// Why `browser` was chosen, e.g. "your default browser".
    pub detected_via: &'static str,
    /// Browser that actually answered the bridge ping, when one did.
    pub connected_browser: Option<String>,
    pub setup_complete: bool,
    pub binary_installed: bool,
    pub responding: bool,
    pub compatible: bool,
    pub missing_actions: Vec<String>,
    pub ready: bool,
}

/// Probes run against whatever tab the user has focused, so each one must be
/// free of side effects. The scroll probe targets a selector that cannot exist:
/// an extension that knows `scroll` answers "Element not found" without moving
/// the page (it used to scroll the user's tab to the top before every action).
const REQUIRED_BRIDGE_ACTION_PROBES: &[(&str, &str)] = &[
    ("evaluate", r#"{"script":"return 1"}"#),
    ("listFrames", "{}"),
    ("scroll", r##"{"selector":"#__jcode_capability_probe__"}"##),
    (
        "uploadFile",
        r#"{"selector":"input[type=file]","filePath":"/tmp/jcode-browser-capability-probe"}"#,
    ),
];

fn jcode_dir() -> PathBuf {
    storage::jcode_dir().unwrap_or_else(|_| {
        jcode_env::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".jcode")
    })
}

fn browser_dir() -> PathBuf {
    jcode_dir().join("browser")
}

pub fn browser_binary_path() -> PathBuf {
    let dir = browser_dir();
    #[cfg(windows)]
    {
        dir.join("browser.exe")
    }
    #[cfg(not(windows))]
    {
        dir.join("browser")
    }
}

fn host_binary_path() -> PathBuf {
    let dir = browser_dir();
    #[cfg(windows)]
    {
        dir.join("firefox-agent-bridge-host.exe")
    }
    #[cfg(not(windows))]
    {
        dir.join("firefox-agent-bridge-host")
    }
}

fn xpi_path() -> PathBuf {
    browser_dir().join("browser-agent-bridge.xpi")
}

fn setup_marker_path() -> PathBuf {
    browser_dir().join(".setup-complete")
}

/// Records which browser `jcode browser setup` last configured, so detection
/// stays stable even if the system default browser changes later.
fn browser_preference_path() -> PathBuf {
    browser_dir().join(".browser")
}

fn extensions_dir() -> PathBuf {
    browser_dir().join("extensions")
}

/// Unpacked Chromium extension, loaded via "Load unpacked" in the browser.
pub fn chromium_extension_dir() -> PathBuf {
    extensions_dir().join("chromium")
}

fn safari_extension_dir() -> PathBuf {
    extensions_dir().join("safari")
}

#[cfg(target_os = "macos")]
fn safari_app_project_dir() -> PathBuf {
    browser_dir().join("safari-app")
}

pub fn saved_browser_preference() -> Option<BrowserKind> {
    std::fs::read_to_string(browser_preference_path())
        .ok()
        .and_then(|s| BrowserKind::parse(&s))
}

fn save_browser_preference(kind: BrowserKind) {
    let _ = std::fs::create_dir_all(browser_dir());
    let _ = std::fs::write(browser_preference_path(), kind.id());
}

/// Which browser jcode should set up and launch.
pub fn detect_target_browser() -> BrowserDetection {
    let env = jcode_env::var("JCODE_BROWSER").ok();
    let env = env
        .as_deref()
        .filter(|v| !v.trim().is_empty() && *v != "auto");
    let installed: Vec<BrowserKind> = browser_detect::ALL_BROWSERS
        .iter()
        .copied()
        .filter(|k| k.is_installed())
        .collect();
    browser_detect::resolve_detection(
        env,
        saved_browser_preference(),
        browser_detect::system_default_browser_id(),
        &installed,
    )
}

/// Resolve an explicit browser request ("auto" or None means detect).
pub fn resolve_target_browser(requested: Option<&str>) -> Result<BrowserDetection> {
    match requested
        .map(str::trim)
        .filter(|r| !r.is_empty() && *r != "auto")
    {
        None => Ok(detect_target_browser()),
        Some(name) => {
            let kind = BrowserKind::parse(name).with_context(|| {
                format!(
                    "Unknown browser '{}'. Supported: auto, firefox, chrome, chromium, edge, brave, opera, safari.",
                    name
                )
            })?;
            if !kind.supported_on_this_os() {
                anyhow::bail!(
                    "{} is not available on this operating system.",
                    kind.display_name()
                );
            }
            Ok(BrowserDetection {
                kind,
                source: browser_detect::DetectionSource::Requested,
                system_default: None,
            })
        }
    }
}

#[path = "browser_session.rs"]
mod browser_session;
pub use browser_session::{
    browser_session_running, ensure_browser_session, ensure_browser_session_for,
    ensure_browser_session_for_async, is_stale_session_target_error, reset_browser_session_for,
};
#[path = "browser_chromium_diag.rs"]
mod browser_chromium_diag;
#[path = "browser_update.rs"]
mod browser_update;
pub use browser_chromium_diag::{ChromiumExtensionState, diagnose_silent_chromium_bridge};
pub use browser_update::{
    BridgeUpdate, auto_update_before_action, installed_bridge_version, update_bridge_if_newer,
};

mod assets;
mod attestation;
mod bridge_cli;
mod launch;
mod readiness;
mod setup;
use assets::*;
pub use attestation::native_host_identity_evidence;
use attestation::*;
use bridge_cli::*;
pub use bridge_cli::{BridgeEnv, apply_bridge_browser_env};
pub use launch::*;
pub use readiness::*;
pub use setup::*;

fn browser_diagnostic(message: String) {
    crate::logging::warn(&message);
    if jcode_env::var("JCODE_BROWSER_DIAGNOSTICS").as_deref() == Ok("1") {
        eprintln!("[browser diagnostic] {message}");
    }
}

fn safe_probe_output_summary(output: &std::process::Output) -> String {
    format!(
        "status={} stdout_bytes={} stderr_bytes={}",
        output.status,
        output.stdout.len(),
        output.stderr.len()
    )
}

#[cfg(any(target_os = "macos", test))]
fn bounded_process_output(
    program: &std::path::Path,
    args: &[&str],
    timeout: std::time::Duration,
) -> Option<String> {
    let Ok(mut child) = jcode_env::command(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return None;
    };
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    browser_diagnostic(format!(
                        "listener_command_exit pid={} status={status}",
                        child.id()
                    ));
                    return None;
                }
                let output = child.wait_with_output().ok()?;
                if output.stdout.len() > 65_536 {
                    return None;
                }
                return String::from_utf8(output.stdout).ok();
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
            _ => {
                browser_diagnostic(format!(
                    "listener_command_deadline pid={} timeout_ms={}",
                    child.id(),
                    timeout.as_millis()
                ));
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Bridge browser name for `kind`, as the extension reports it.
pub fn bridge_browser_name(kind: BrowserKind) -> &'static str {
    kind.id()
}

pub fn is_browser_command(command: &str) -> bool {
    let trimmed = command.trim_start();
    trimmed.starts_with("browser ") || trimmed == "browser" || trimmed.starts_with("browser\t")
}

pub fn is_setup_complete() -> bool {
    setup_marker_path().exists() && browser_binary_path().exists() && host_binary_path().exists()
}

fn mark_setup_complete() -> Result<()> {
    let marker = setup_marker_path();
    std::fs::write(&marker, chrono::Utc::now().to_rfc3339())?;
    Ok(())
}

fn mark_setup_complete_for(kind: BrowserKind) -> Result<()> {
    save_browser_preference(kind);
    mark_setup_complete()
}

pub fn rewrite_command_with_full_path(command: &str) -> String {
    let bin = browser_binary_path();
    if !bin.exists() {
        return command.to_string();
    }
    let trimmed = command.trim_start();
    if trimmed == "browser" {
        bin.to_string_lossy().to_string()
    } else if let Some(rest) = trimmed.strip_prefix("browser ") {
        format!("{} {}", bin.to_string_lossy(), rest)
    } else if let Some(rest) = trimmed.strip_prefix("browser\t") {
        format!("{} {}", bin.to_string_lossy(), rest)
    } else {
        command.to_string()
    }
}

/// Whether the reply identifies the exact requested browser. Sharing an
/// extension build does not make Chromium browsers interchangeable.
fn ping_matches(info: &serde_json::Value, kind: BrowserKind) -> bool {
    match info.get("browser").and_then(|b| b.as_str()) {
        // An identity-less reply cannot prove which browser owns the host.
        None => false,
        Some(reported) => BrowserKind::parse(reported).is_some_and(|r| r == kind),
    }
}

/// Parse `v1.2.3` / `1.2.3` into comparable numbers. Pre-release suffixes
/// (`-rc1`) are ignored, which is fine for this repo's plain version tags.
fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next()?;
    let mut nums = [0u64; 3];
    for (i, part) in core.split('.').enumerate() {
        let slot = nums.get_mut(i)?;
        let Ok(n) = part.parse::<u64>() else {
            return None;
        };
        *slot = n;
    }
    Some((nums[0], nums[1], nums[2]))
}

fn connected_matches(status: &BrowserStatus, kind: BrowserKind) -> bool {
    status_answered_by(status, kind)
}

/// Whether the bridge that answered is exactly `kind` (not just its family).
/// Each browser runs its own host, and the CLI falls back to another
/// browser's host when `kind` has none, so a responding bridge alone does
/// not mean `kind` is ready (#1743).
pub fn status_answered_by(status: &BrowserStatus, kind: BrowserKind) -> bool {
    match status.connected_browser.as_deref() {
        None => false,
        Some(reported) => BrowserKind::parse(reported).is_some_and(|r| r == kind),
    }
}

#[path = "browser_native_host.rs"]
mod native_host;
use native_host::*;

/// Whether the Safari relay host is running. The relay binds its extension
/// port before the agent port, and other browsers' hosts never take the relay
/// port, so this stays accurate when another browser's host owns 8766 (#1720).
fn bridge_port_open() -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], BRIDGE_RELAY_PORT)),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

/// Safari cannot launch native messaging hosts, so jcode runs the host in
/// relay mode and the Safari extension dials it. Returns whether a new host
/// was started.
pub fn ensure_relay_host_running() -> Result<bool> {
    if bridge_port_open() {
        return Ok(false);
    }
    let host = host_binary_path();
    anyhow::ensure!(host.exists(), "Host binary not found at {}", host.display());
    let mut cmd = jcode_env::command(&host);
    cmd.arg("--relay")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = platform::spawn_detached(&mut cmd).context("Failed to start relay host")?;
    platform::reap_detached(child);
    Ok(true)
}

#[cfg(test)]
#[allow(clippy::await_holding_lock)]
#[path = "browser_tests.rs"]
mod browser_tests;

#[cfg(all(test, unix))]
#[path = "browser_attestation_tests.rs"]
mod attestation_tests;
