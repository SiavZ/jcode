// Purpose: Define browser kinds, launch identifiers, installation checks and native messaging locations.
// Invariants: Keep families distinct from browser identities and restrict Safari support to macOS.
// Outbound module/file tree:
// crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser_detect_tests.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser_macos_live_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser_chromium_diag.rs
// ├── crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser_detect_tests.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_session_tests.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// ├── crates/jcode-base/src/browser_tests/probes.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/lib.rs
// └── src/cli/commands/browser.rs
//! Detect which browser the user actually uses so the browser bridge can be
//! installed into it (Firefox, Chromium-family browsers, or Safari).
//!
//! Resolution order:
//! 1. `JCODE_BROWSER` environment variable
//! 2. The browser a previous `jcode browser setup` was completed for
//! 3. The operating system's default web browser, when supported
//! 4. The first supported browser that is installed
//! 5. Firefox

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserKind {
    Firefox,
    Chrome,
    Chromium,
    Edge,
    Brave,
    Opera,
    Safari,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFamily {
    /// Firefox: MV2 XPI + native messaging.
    Gecko,
    /// Chrome, Chromium, Edge, Brave: MV3 unpacked extension + native messaging.
    Chromium,
    /// Safari: MV3 web extension inside a macOS app + host WebSocket relay.
    Safari,
}

/// Why a particular browser was chosen. Reported in status output so users can
/// see (and override) the decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectionSource {
    Requested,
    EnvOverride,
    SavedPreference,
    SystemDefault,
    Installed,
    Fallback,
}

impl DetectionSource {
    pub fn describe(&self) -> &'static str {
        match self {
            DetectionSource::Requested => "requested explicitly",
            DetectionSource::EnvOverride => "set by JCODE_BROWSER",
            DetectionSource::SavedPreference => "configured by a previous `jcode browser setup`",
            DetectionSource::SystemDefault => "your default browser",
            DetectionSource::Installed => "installed (your default browser is not supported)",
            DetectionSource::Fallback => "fallback (no supported browser detected)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserDetection {
    pub kind: BrowserKind,
    pub source: DetectionSource,
    /// Raw identifier of the system default browser, when one was found.
    pub system_default: Option<String>,
}

pub const ALL_BROWSERS: &[BrowserKind] = &[
    BrowserKind::Firefox,
    BrowserKind::Chrome,
    BrowserKind::Edge,
    BrowserKind::Brave,
    BrowserKind::Chromium,
    BrowserKind::Opera,
    BrowserKind::Safari,
];

impl BrowserKind {
    pub fn id(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "firefox",
            BrowserKind::Chrome => "chrome",
            BrowserKind::Chromium => "chromium",
            BrowserKind::Edge => "edge",
            BrowserKind::Brave => "brave",
            BrowserKind::Opera => "opera",
            BrowserKind::Safari => "safari",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "Firefox",
            BrowserKind::Chrome => "Google Chrome",
            BrowserKind::Chromium => "Chromium",
            BrowserKind::Edge => "Microsoft Edge",
            BrowserKind::Brave => "Brave",
            BrowserKind::Opera => "Opera",
            BrowserKind::Safari => "Safari",
        }
    }

    pub fn family(self) -> BrowserFamily {
        match self {
            BrowserKind::Firefox => BrowserFamily::Gecko,
            BrowserKind::Safari => BrowserFamily::Safari,
            _ => BrowserFamily::Chromium,
        }
    }

    pub fn parse(value: &str) -> Option<BrowserKind> {
        match value.trim().to_ascii_lowercase().as_str() {
            "firefox" | "ff" | "gecko" => Some(BrowserKind::Firefox),
            "chrome" | "google-chrome" | "googlechrome" => Some(BrowserKind::Chrome),
            "chromium" => Some(BrowserKind::Chromium),
            "edge" | "msedge" | "microsoft-edge" => Some(BrowserKind::Edge),
            "brave" | "brave-browser" => Some(BrowserKind::Brave),
            "opera" | "opera-stable" | "opera-browser" | "opera-gx" => Some(BrowserKind::Opera),
            "safari" => Some(BrowserKind::Safari),
            _ => None,
        }
    }

    /// Whether the bridge can support this browser on the current OS.
    pub fn supported_on_this_os(self) -> bool {
        !matches!(self, BrowserKind::Safari) || cfg!(target_os = "macos")
    }

    /// The URL of the browser's extension management page.
    pub fn extensions_page(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "about:addons",
            BrowserKind::Edge => "edge://extensions",
            BrowserKind::Brave => "brave://extensions",
            BrowserKind::Opera => "opera://extensions",
            BrowserKind::Safari => "Safari > Settings > Extensions",
            BrowserKind::Chrome | BrowserKind::Chromium => "chrome://extensions",
        }
    }

    /// Process names (Linux `comm`, macOS process name, or Windows image name).
    pub fn process_names(self) -> &'static [&'static str] {
        #[cfg(target_os = "macos")]
        {
            match self {
                BrowserKind::Firefox => &["firefox"],
                BrowserKind::Chrome => &["Google Chrome"],
                BrowserKind::Chromium => &["Chromium"],
                BrowserKind::Edge => &["Microsoft Edge"],
                BrowserKind::Brave => &["Brave Browser"],
                BrowserKind::Opera => &["Opera", "Opera GX"],
                BrowserKind::Safari => &["Safari"],
            }
        }
        #[cfg(target_os = "windows")]
        {
            match self {
                BrowserKind::Firefox => &["firefox.exe"],
                BrowserKind::Chrome | BrowserKind::Chromium => &["chrome.exe"],
                BrowserKind::Edge => &["msedge.exe"],
                BrowserKind::Brave => &["brave.exe"],
                BrowserKind::Opera => &["opera.exe"],
                BrowserKind::Safari => &[],
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            // Linux truncates comm to 15 characters.
            match self {
                BrowserKind::Firefox => &["firefox", "firefox-bin", "firefox-esr"],
                BrowserKind::Chrome => &["chrome", "google-chrome"],
                BrowserKind::Chromium => &["chromium", "chromium-browse"],
                BrowserKind::Edge => &["msedge", "microsoft-edge"],
                BrowserKind::Brave => &["brave", "brave-browser"],
                BrowserKind::Opera => &["opera"],
                BrowserKind::Safari => &[],
            }
        }
    }

    /// Executables to try on Linux, in order.
    pub fn linux_commands(self) -> &'static [&'static [&'static str]] {
        match self {
            BrowserKind::Opera => &[&["opera"], &["opera-stable"]],
            BrowserKind::Firefox => &[
                &["firefox"],
                &["firefox-esr"],
                &["flatpak", "run", "org.mozilla.firefox"],
            ],
            BrowserKind::Chrome => &[
                &["google-chrome-stable"],
                &["google-chrome"],
                &["flatpak", "run", "com.google.Chrome"],
            ],
            BrowserKind::Chromium => &[
                &["chromium"],
                &["chromium-browser"],
                &["flatpak", "run", "org.chromium.Chromium"],
            ],
            BrowserKind::Edge => &[
                &["microsoft-edge-stable"],
                &["microsoft-edge"],
                &["flatpak", "run", "com.microsoft.Edge"],
            ],
            BrowserKind::Brave => &[
                &["brave-browser"],
                &["brave"],
                &["flatpak", "run", "com.brave.Browser"],
            ],
            BrowserKind::Safari => &[],
        }
    }

    pub fn flatpak_id(self) -> Option<&'static str> {
        match self {
            BrowserKind::Firefox => Some("org.mozilla.firefox"),
            BrowserKind::Chrome => Some("com.google.Chrome"),
            BrowserKind::Chromium => Some("org.chromium.Chromium"),
            BrowserKind::Edge => Some("com.microsoft.Edge"),
            BrowserKind::Brave => Some("com.brave.Browser"),
            BrowserKind::Opera => None,
            BrowserKind::Safari => None,
        }
    }

    /// macOS application name used with `open -a`.
    pub fn macos_app_name(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "Firefox",
            BrowserKind::Chrome => "Google Chrome",
            BrowserKind::Chromium => "Chromium",
            BrowserKind::Edge => "Microsoft Edge",
            BrowserKind::Brave => "Brave Browser",
            BrowserKind::Opera => "Opera",
            BrowserKind::Safari => "Safari",
        }
    }

    pub fn macos_bundle_id(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "org.mozilla.firefox",
            BrowserKind::Chrome => "com.google.Chrome",
            BrowserKind::Chromium => "org.chromium.Chromium",
            BrowserKind::Edge => "com.microsoft.edgemac",
            BrowserKind::Brave => "com.brave.Browser",
            BrowserKind::Opera => "com.operasoftware.Opera",
            BrowserKind::Safari => "com.apple.Safari",
        }
    }

    /// Windows `start` target (resolved through App Paths).
    pub fn windows_start_target(self) -> &'static str {
        match self {
            BrowserKind::Firefox => "firefox",
            BrowserKind::Chrome | BrowserKind::Chromium => "chrome",
            BrowserKind::Edge => "msedge",
            BrowserKind::Brave => "brave",
            BrowserKind::Opera => "opera",
            BrowserKind::Safari => "",
        }
    }

    /// Per-user Chromium native messaging registry key (Windows).
    pub fn windows_native_host_registry_roots(self) -> &'static [&'static str] {
        match self {
            BrowserKind::Firefox => &[r"HKCU\Software\Mozilla\NativeMessagingHosts"],
            BrowserKind::Chrome => &[r"HKCU\Software\Google\Chrome\NativeMessagingHosts"],
            BrowserKind::Chromium => &[r"HKCU\Software\Chromium\NativeMessagingHosts"],
            BrowserKind::Opera => &[r"HKCU\Software\Google\Chrome\NativeMessagingHosts"],
            BrowserKind::Edge => &[r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts"],
            // Brave reads Chrome's key on Windows as well as its own.
            BrowserKind::Brave => &[
                r"HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
                r"HKCU\Software\Google\Chrome\NativeMessagingHosts",
            ],
            BrowserKind::Safari => &[],
        }
    }

    /// Per-user directories where this browser looks for native messaging
    /// host manifests (Linux and macOS; Windows uses the registry).
    pub fn native_messaging_dirs(self) -> Vec<PathBuf> {
        let Some(home) = jcode_env::home_dir() else {
            return Vec::new();
        };
        #[cfg(target_os = "macos")]
        {
            let support = home.join("Library").join("Application Support");
            match self {
                BrowserKind::Firefox => vec![support.join("Mozilla").join("NativeMessagingHosts")],
                BrowserKind::Chrome => {
                    vec![
                        support
                            .join("Google")
                            .join("Chrome")
                            .join("NativeMessagingHosts"),
                    ]
                }
                BrowserKind::Chromium => {
                    vec![support.join("Chromium").join("NativeMessagingHosts")]
                }
                BrowserKind::Edge => {
                    vec![support.join("Microsoft Edge").join("NativeMessagingHosts")]
                }
                BrowserKind::Brave => vec![
                    // brave-core/app/brave_main_delegate.cc overrides the
                    // native host path to Chrome's macOS directory.
                    support
                        .join("Google")
                        .join("Chrome")
                        .join("NativeMessagingHosts"),
                ],
                BrowserKind::Opera => vec![
                    // Opera's native messaging documentation specifies Chrome's
                    // path. Also register its own profile lookup directory.
                    support.join("Google/Chrome/NativeMessagingHosts"),
                    support
                        .join("com.operasoftware.Opera")
                        .join("NativeMessagingHosts"),
                ],
                BrowserKind::Safari => Vec::new(),
            }
        }
        #[cfg(target_os = "windows")]
        {
            let data =
                jcode_env::data_dir().unwrap_or_else(|| home.join("AppData").join("Roaming"));
            match self {
                BrowserKind::Firefox => vec![data.join("Mozilla").join("NativeMessagingHosts")],
                BrowserKind::Safari => Vec::new(),
                other => vec![
                    data.join("jcode")
                        .join("NativeMessagingHosts")
                        .join(other.id()),
                ],
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let config = home.join(".config");
            match self {
                BrowserKind::Firefox => vec![home.join(".mozilla").join("native-messaging-hosts")],
                BrowserKind::Chrome => {
                    vec![config.join("google-chrome").join("NativeMessagingHosts")]
                }
                BrowserKind::Chromium => vec![config.join("chromium").join("NativeMessagingHosts")],
                BrowserKind::Opera => vec![config.join("opera").join("NativeMessagingHosts")],
                BrowserKind::Edge => {
                    vec![config.join("microsoft-edge").join("NativeMessagingHosts")]
                }
                BrowserKind::Brave => vec![
                    config
                        .join("BraveSoftware")
                        .join("Brave-Browser")
                        .join("NativeMessagingHosts"),
                ],
                BrowserKind::Safari => Vec::new(),
            }
        }
    }

    pub fn is_installed(self) -> bool {
        if !self.supported_on_this_os() {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            if self == BrowserKind::Safari {
                return true;
            }
            let app = format!("{}.app", self.macos_app_name());
            let mut roots = vec![PathBuf::from("/Applications")];
            if let Some(home) = jcode_env::home_dir() {
                roots.push(home.join("Applications"));
            }
            roots.iter().any(|root| root.join(&app).exists())
        }
        #[cfg(target_os = "windows")]
        {
            let rel: &[&str] = match self {
                BrowserKind::Firefox => &[r"Mozilla Firefox\firefox.exe"],
                BrowserKind::Chrome => &[r"Google\Chrome\Application\chrome.exe"],
                BrowserKind::Chromium => &[r"Chromium\Application\chrome.exe"],
                BrowserKind::Edge => &[r"Microsoft\Edge\Application\msedge.exe"],
                BrowserKind::Brave => &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
                BrowserKind::Opera => &[r"Programs\Opera\launcher.exe", r"Opera\launcher.exe"],
                BrowserKind::Safari => &[],
            };
            ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .iter()
                .filter_map(|var| jcode_env::var_os(var).map(PathBuf::from))
                .any(|root| rel.iter().any(|r| root.join(r).exists()))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let on_path = self
                .linux_commands()
                .iter()
                .filter(|cmd| cmd[0] != "flatpak")
                .any(|cmd| find_in_path(cmd[0]).is_some());
            on_path || self.flatpak_id().is_some_and(flatpak_installed)
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = jcode_env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn flatpak_installed(app_id: &str) -> bool {
    let mut roots = vec![PathBuf::from("/var/lib/flatpak/app")];
    if let Some(home) = jcode_env::home_dir() {
        roots.push(home.join(".local/share/flatpak/app"));
    }
    roots.iter().any(|root| root.join(app_id).exists())
}

mod resolution;
pub use resolution::*;

#[cfg(test)]
#[path = "browser_detect_tests.rs"]
mod browser_detect_tests;
