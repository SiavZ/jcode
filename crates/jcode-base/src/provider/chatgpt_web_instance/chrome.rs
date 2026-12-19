// Purpose: Find the platform browser, construct private launch arguments and arbitrate profile ownership.
// Invariants: Honor explicit binary selection and require exclusive profile access. Ignore stale handoff markers.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/chrome.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/chrome.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// └── crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
use super::*;

/// Dedicated browser profile. Holds the ChatGPT session cookies, so it is
/// created owner-only and never shared with the user's own browser.
pub fn profile_dir() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?
        .join("chatgpt-web")
        .join("profile"))
}

/// Chrome or Chromium for the private instance.
/// `JCODE_CHATGPT_WEB_CHROME` overrides discovery.
pub fn find_chrome() -> Option<PathBuf> {
    let configured = jcode_env::var_os("JCODE_CHATGPT_WEB_CHROME")
        .map(PathBuf::from)
        .or_else(|| {
            crate::config::config()
                .provider
                .chatgpt_web_browser
                .as_ref()
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        });
    find_chrome_in(
        configured,
        jcode_env::var_os("PATH"),
        APP_CANDIDATES,
        jcode_env::home_dir(),
    )
}

const PATH_CANDIDATES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "chrome",
];

#[cfg(target_os = "macos")]
const APP_CANDIDATES: &[&str] = &[
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
];
#[cfg(not(target_os = "macos"))]
const APP_CANDIDATES: &[&str] = &[];

pub(super) fn find_chrome_in(
    explicit: Option<PathBuf>,
    path: Option<std::ffi::OsString>,
    apps: &[&str],
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(explicit) = explicit {
        return explicit.is_file().then_some(explicit);
    }
    let on_path = path.as_ref().and_then(|path| {
        PATH_CANDIDATES.iter().find_map(|name| {
            std::env::split_paths(path)
                // On WSL, PATH usually includes Windows directories. Windows
                // executables cannot use the DevTools pipe, so never pick them.
                .filter(|dir| !is_windows_mount(dir))
                .map(|dir| dir.join(name))
                .find(|candidate| candidate.is_file())
        })
    });
    if on_path.is_some() {
        return on_path;
    }
    if let Some(app) = apps.iter().map(PathBuf::from).find(|app| app.is_file()) {
        return Some(app);
    }
    // Playwright's downloaded Chromium (`npx playwright install chromium`),
    // newest build first. Linux and macOS layouts.
    let cache = home?.join(".cache").join("ms-playwright");
    let mut builds: Vec<(u32, PathBuf)> = std::fs::read_dir(&cache)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let build = name.strip_prefix("chromium-")?.parse::<u32>().ok()?;
            [
                "chrome-linux64/chrome",
                "chrome-linux/chrome",
                "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
                "chrome-mac-arm64/Chromium.app/Contents/MacOS/Chromium",
            ]
            .iter()
            .map(|relative| entry.path().join(relative))
            .find(|binary| binary.is_file())
            .map(|binary| (build, binary))
        })
        .collect();
    builds.sort();
    builds.pop().map(|(_, binary)| binary)
}

/// `/mnt/<drive>/...` on WSL.
pub(super) fn is_windows_mount(dir: &Path) -> bool {
    let mut components = dir.components();
    matches!(components.next(), Some(std::path::Component::RootDir))
        && components.next().map(|c| c.as_os_str()) == Some(std::ffi::OsStr::new("mnt"))
        && components
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .is_some_and(|drive| drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Whether a visible sign-in window can be shown in this session.
pub fn display_available() -> bool {
    display_available_with(
        cfg!(target_os = "macos"),
        jcode_env::var_os("DISPLAY"),
        jcode_env::var_os("WAYLAND_DISPLAY"),
    )
}

pub(super) fn display_available_with(
    macos: bool,
    display: Option<std::ffi::OsString>,
    wayland: Option<std::ffi::OsString>,
) -> bool {
    let set = |value: Option<std::ffi::OsString>| value.is_some_and(|value| !value.is_empty());
    macos || set(display) || set(wayland)
}

/// Headless Chrome calls itself "HeadlessChrome", which ChatGPT's Cloudflare
/// check blocks (the page never leaves "Just a moment"). The normal desktop
/// identity of the same major version passes it.
pub(super) fn desktop_user_agent(version_output: &str) -> Option<String> {
    let major: u32 = version_output
        .split_whitespace()
        .find_map(|word| word.split('.').next()?.parse().ok())?;
    let platform = if cfg!(target_os = "macos") {
        "Macintosh; Intel Mac OS X 10_15_7"
    } else {
        "X11; Linux x86_64"
    };
    Some(format!(
        "Mozilla/5.0 ({platform}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    ))
}

/// Command-line arguments for the private instance. Headless runs never show
/// a window. The visible variant is used only for signing in.
pub fn chrome_args(profile: &Path, headless: bool, user_agent: Option<&str>) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", profile.display()),
        "--remote-debugging-pipe".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-features=Translate,MediaRouter".to_string(),
        "--disable-background-timer-throttling".to_string(),
        "--disable-renderer-backgrounding".to_string(),
        "--disable-backgrounding-occluded-windows".to_string(),
        "--password-store=basic".to_string(),
    ];
    // Truly headless: macOS pulls an off-screen window back onto the screen
    // and focuses it, so a "parked" real window is not invisible.
    if headless {
        args.push("--headless=new".to_string());
        args.push("--window-size=1280,900".to_string());
    }
    if let Some(user_agent) = user_agent {
        args.push(format!("--user-agent={user_agent}"));
    }
    args.push("about:blank".to_string());
    args
}

/// Cross-process lock on the private profile. Chrome allows one process per
/// profile, so concurrent jcode processes (daemon and CLI) take turns.
pub(super) struct ProfileLock {
    _file: std::fs::File,
}

/// Marker another jcode process writes while it waits for the profile. An
/// idle holder sees it and hands the profile over instead of keeping it until
/// its idle timeout.
pub(super) fn handoff_request_path(profile: &Path) -> PathBuf {
    profile.parent().unwrap_or(profile).join("profile.wanted")
}

/// Waiters rewrite the marker every poll, so a stale one (left by a cancelled
/// or killed waiter, or removed by another waiter's win) stops counting.
pub(super) fn handoff_requested(profile: &Path) -> bool {
    std::fs::metadata(handoff_request_path(profile))
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| {
            modified
                .elapsed()
                .is_ok_and(|age| age < Duration::from_secs(2))
        })
}

impl ProfileLock {
    #[cfg(unix)]
    pub(super) async fn acquire(profile: &Path) -> Result<Self> {
        use std::os::unix::io::AsRawFd;
        let parent = profile.parent().unwrap_or(profile);
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(parent.join("profile.lock"))
            .context("Failed to open the ChatGPT web profile lock")?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
        let mut requested = false;
        let result = loop {
            // SAFETY: flock on an owned, open file descriptor.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                break Ok(Self { _file: file });
            }
            // Ask an idle holder (for example the daemon) to hand over.
            let _ = std::fs::write(
                handoff_request_path(profile),
                std::process::id().to_string(),
            );
            requested = true;
            if tokio::time::Instant::now() >= deadline {
                break Err(anyhow::anyhow!(
                    "Another jcode process kept ChatGPT web busy for 15 minutes"
                ));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        if requested {
            let _ = std::fs::remove_file(handoff_request_path(profile));
        }
        result
    }
}
