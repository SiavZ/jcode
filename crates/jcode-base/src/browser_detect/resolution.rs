// Purpose: Map desktop, LaunchServices and Windows associations to a supported browser selection.
// Invariants: Prefer explicit environment and saved choices before the system default, installed alternatives and fallback.
// Outbound module/file tree:
// crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: OS default browser settings [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_detect_tests.rs
// └── crates/jcode-base/src/browser_gx_tests.rs
use super::*;

/// Map a Linux `.desktop` id (from `xdg-settings get default-web-browser`).
pub fn browser_from_linux_desktop_id(desktop_id: &str) -> Option<BrowserKind> {
    let id = desktop_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return None;
    }
    if id.contains("firefox") {
        Some(BrowserKind::Firefox)
    } else if id.contains("google-chrome") || id.contains("com.google.chrome") {
        Some(BrowserKind::Chrome)
    } else if id.contains("microsoft-edge") || id.contains("com.microsoft.edge") {
        Some(BrowserKind::Edge)
    } else if id.contains("brave") {
        Some(BrowserKind::Brave)
    } else if id.contains("opera") {
        Some(BrowserKind::Opera)
    } else if id.contains("chromium") {
        Some(BrowserKind::Chromium)
    } else {
        None
    }
}

/// Map a macOS bundle id (LaunchServices https handler).
pub fn browser_from_macos_bundle_id(bundle_id: &str) -> Option<BrowserKind> {
    match bundle_id.trim().to_ascii_lowercase().as_str() {
        "org.mozilla.firefox" | "org.mozilla.firefoxdeveloperedition" | "org.mozilla.nightly" => {
            Some(BrowserKind::Firefox)
        }
        "com.google.chrome"
        | "com.google.chrome.beta"
        | "com.google.chrome.dev"
        | "com.google.chrome.canary" => Some(BrowserKind::Chrome),
        "org.chromium.chromium" => Some(BrowserKind::Chromium),
        "com.microsoft.edgemac" | "com.microsoft.edgemac.beta" | "com.microsoft.edgemac.dev" => {
            Some(BrowserKind::Edge)
        }
        "com.brave.browser" | "com.brave.browser.beta" | "com.brave.browser.nightly" => {
            Some(BrowserKind::Brave)
        }
        "com.apple.safari" | "com.apple.safaritechnologypreview" => Some(BrowserKind::Safari),
        "com.operasoftware.opera"
        | "com.operasoftware.operagx"
        | "com.operasoftware.operanext"
        | "com.operasoftware.operadeveloper" => Some(BrowserKind::Opera),
        _ => None,
    }
}

/// Map a Windows https `UserChoice` ProgId.
pub fn browser_from_windows_prog_id(prog_id: &str) -> Option<BrowserKind> {
    let id = prog_id.trim().to_ascii_lowercase();
    if id.starts_with("firefoxurl") {
        Some(BrowserKind::Firefox)
    } else if id.starts_with("chromehtml") {
        Some(BrowserKind::Chrome)
    } else if id.starts_with("msedgehtm") {
        Some(BrowserKind::Edge)
    } else if id.starts_with("bravehtml") {
        Some(BrowserKind::Brave)
    } else if id.starts_with("operastable") || id.starts_with("operahtml") {
        Some(BrowserKind::Opera)
    } else if id.starts_with("chromiumhtm") {
        Some(BrowserKind::Chromium)
    } else {
        None
    }
}

/// Extract the https handler bundle id from LaunchServices JSON (the output
/// of `plutil -convert json` on `com.apple.launchservices.secure.plist`).
pub fn macos_default_bundle_from_launchservices(json: &serde_json::Value) -> Option<String> {
    let handlers = json.get("LSHandlers")?.as_array()?;
    for scheme in ["https", "http"] {
        if let Some(handler) = handlers.iter().find(|h| {
            h.get("LSHandlerURLScheme")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
        }) && let Some(bundle) = handler.get("LSHandlerRoleAll").and_then(|v| v.as_str())
        {
            return Some(bundle.to_string());
        }
    }
    None
}

/// Raw identifier of the OS default web browser, if it can be determined.
pub fn system_default_browser_id() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let home = jcode_env::home_dir()?;
        let plist = home.join(
            "Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist",
        );
        if !plist.exists() {
            // No handler overrides recorded: Safari is the default.
            return Some("com.apple.Safari".to_string());
        }
        let output = jcode_env::command("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&plist)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
        Some(
            macos_default_bundle_from_launchservices(&json)
                .unwrap_or_else(|| "com.apple.Safari".to_string()),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let output = jcode_env::command("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
                "/v",
                "ProgId",
            ])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .find(|line| line.contains("ProgId"))
            .and_then(|line| line.split_whitespace().last())
            .map(str::to_string)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let output = jcode_env::command("xdg-settings")
            .args(["get", "default-web-browser"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!id.is_empty()).then_some(id)
    }
}

pub fn browser_from_system_id(id: &str) -> Option<BrowserKind> {
    #[cfg(target_os = "macos")]
    {
        browser_from_macos_bundle_id(id)
    }
    #[cfg(target_os = "windows")]
    {
        browser_from_windows_prog_id(id)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        browser_from_linux_desktop_id(id)
    }
}

/// Pure resolution step, separated from environment probing for testing.
pub fn resolve_detection(
    env_override: Option<&str>,
    saved: Option<BrowserKind>,
    system_default: Option<String>,
    installed: &[BrowserKind],
) -> BrowserDetection {
    if let Some(kind) = env_override
        .and_then(BrowserKind::parse)
        .filter(|k| k.supported_on_this_os())
    {
        return BrowserDetection {
            kind,
            source: DetectionSource::EnvOverride,
            system_default,
        };
    }
    if let Some(kind) = saved.filter(|k| k.supported_on_this_os()) {
        return BrowserDetection {
            kind,
            source: DetectionSource::SavedPreference,
            system_default,
        };
    }
    if let Some(kind) = system_default
        .as_deref()
        .and_then(browser_from_system_id)
        .filter(|k| k.supported_on_this_os())
    {
        return BrowserDetection {
            kind,
            source: DetectionSource::SystemDefault,
            system_default,
        };
    }
    if let Some(kind) = installed.iter().copied().find(|k| k.supported_on_this_os()) {
        return BrowserDetection {
            kind,
            source: DetectionSource::Installed,
            system_default,
        };
    }
    BrowserDetection {
        kind: BrowserKind::Firefox,
        source: DetectionSource::Fallback,
        system_default,
    }
}
