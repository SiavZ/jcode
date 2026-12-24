// Purpose: Queue notification envelopes and route activation back to the originating terminal.
// Invariants: Validate terminal identifiers, publish complete inbox files atomically and reap spawned helper processes.
// Outbound module/file tree:
// crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-app-core/src/notifications/desktop.rs
// ├── crates/jcode-app-core/src/notifications/dispatch.rs
// ├── crates/jcode-app-core/src/notifications_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-notify-email/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: macOS notification broker [runtime]
// ├── external: macOS open [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── tests/support/notification_reaping.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-app-core/src/ambient/runner.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/notifications/desktop.rs
// ├── crates/jcode-app-core/src/notifications/dispatch.rs
// ├── crates/jcode-app-core/src/notifications_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// └── src/cli/startup.rs
//! Notification dispatcher for ambient mode.
//!
//! Sends notifications via:
//! - ntfy.sh (push notifications to phone)
//! - Desktop notifications (notify-send)
//! - Email (SMTP via lettre)
//!
//! All sends are fire-and-forget: errors are logged, never block.

use crate::config::{SafetyConfig, config};
use crate::logging;
use crate::safety::AmbientTranscript;

use jcode_notify_email::{
    ReplyAction, SendEmailRequest, build_permission_email_html, poll_imap_once, send_email,
};
pub use jcode_notify_email::{extract_permission_id, parse_permission_reply};

/// Stable schema version for files handed to the bundled macOS notification
/// broker. The broker ignores payloads with a newer schema instead of guessing
/// at their meaning.
pub const MACOS_NOTIFICATION_SCHEMA_VERSION: u32 = 1;

/// The terminal route attached to a macOS turn notification.
///
/// `tty` is the strongest identifier available across Terminal.app and iTerm2:
/// both expose it in their AppleScript dictionaries, so a notification click
/// can select the exact originating tab/session. Ghostty currently exposes no
/// supported per-surface activation API, so its route intentionally degrades to
/// activating the application.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacosTerminalKind {
    AppleTerminal,
    Iterm2,
    Ghostty,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MacosNotificationOrigin {
    pub terminal: MacosTerminalKind,
    pub bundle_id: Option<String>,
    pub tty: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MacosNotificationEnvelope {
    pub schema_version: u32,
    pub notification_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    pub sound: Option<String>,
    pub origin: MacosNotificationOrigin,
}
mod desktop;
mod dispatch;
#[cfg(all(test, target_os = "macos"))]
use desktop::{build_macos_notification_script, resolve_macos_host_terminal_bundle_id};
pub use desktop::{send_desktop_notification, send_desktop_notification_rich};
pub use dispatch::{NotificationDispatcher, Priority, imap_reply_loop};
#[cfg(test)]
use dispatch::{format_cycle_body_detailed, format_cycle_body_safe};

// ---------------------------------------------------------------------------
// Desktop (cross-platform, fire-and-forget)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
const MACOS_NOTIFICATION_BROKER_APP_NAME: &str = "Jcode Notifications.app";
#[cfg(target_os = "macos")]
const MACOS_NOTIFICATION_BROKER_EXECUTABLE: &str = "jcode-notification-broker";

impl MacosNotificationOrigin {
    /// Capture the terminal route for the local client which owns this process.
    pub fn detect() -> Self {
        let tty = controlling_tty();
        Self::from_values(
            &jcode_env::var("TERM_PROGRAM").unwrap_or_default(),
            &jcode_env::var("TERM").unwrap_or_default(),
            tty.as_deref(),
            jcode_env::var("TERM_SESSION_ID").ok().as_deref(),
            jcode_env::var("ITERM_SESSION_ID").ok().as_deref(),
            jcode_env::var("GHOSTTY_RESOURCES_DIR").is_ok()
                || jcode_env::var("GHOSTTY_BIN_DIR").is_ok(),
        )
    }

    fn from_values(
        term_program: &str,
        term: &str,
        tty: Option<&str>,
        term_session_id: Option<&str>,
        iterm_session_id: Option<&str>,
        has_ghostty_env: bool,
    ) -> Self {
        let term_program_lower = term_program.to_ascii_lowercase();
        let term_lower = term.to_ascii_lowercase();
        let (terminal, bundle_id, session_id) =
            if term_program_lower == "iterm.app" || iterm_session_id.is_some() {
                (
                    MacosTerminalKind::Iterm2,
                    Some("com.googlecode.iterm2".to_string()),
                    iterm_session_id,
                )
            } else if term_program_lower == "apple_terminal" {
                (
                    MacosTerminalKind::AppleTerminal,
                    Some("com.apple.Terminal".to_string()),
                    term_session_id,
                )
            } else if has_ghostty_env
                || term_program_lower == "ghostty"
                || term_lower.contains("ghostty")
            {
                (
                    MacosTerminalKind::Ghostty,
                    Some("com.mitchellh.ghostty".to_string()),
                    term_session_id,
                )
            } else {
                (MacosTerminalKind::Unknown, None, term_session_id)
            };

        Self {
            terminal,
            bundle_id,
            tty: tty.filter(|value| valid_tty(value)).map(str::to_string),
            session_id: session_id
                .filter(|value| valid_route_identifier(value))
                .map(str::to_string),
        }
    }
}

fn valid_tty(value: &str) -> bool {
    value.starts_with("/dev/tty")
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-'))
}

fn valid_route_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

#[cfg(unix)]
fn controlling_tty() -> Option<String> {
    jcode_sys::ttyname(std::io::stdin())
}

#[cfg(not(unix))]
fn controlling_tty() -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn macos_notification_broker_app_path() -> Option<std::path::PathBuf> {
    if let Some(path) = jcode_env::var_os("JCODE_MACOS_NOTIFICATION_BROKER_APP") {
        return Some(path.into());
    }
    let home = jcode_env::home_dir()?;
    let jcode_home = match crate::storage::user_jcode_dir() {
        Ok(dir) => dir,
        Err(error) => {
            logging::warn(&format!("macOS notification broker unavailable: {error}"));
            return None;
        }
    };
    // Current location: hidden beside the inbox so Spotlight and Launchpad do
    // not list the faceless helper as a second "Jcode" app. Older CLIs
    // published it in ~/Applications; keep using that copy until the next
    // interactive launch migrates it.
    let current = jcode_home
        .join("notifications")
        .join("macos")
        .join(MACOS_NOTIFICATION_BROKER_APP_NAME);
    if current.is_dir() {
        return Some(current);
    }
    let legacy = home
        .join("Applications")
        .join(MACOS_NOTIFICATION_BROKER_APP_NAME);
    Some(if legacy.is_dir() { legacy } else { current })
}

/// The durable inbox consumed by the bundled macOS broker.
pub fn macos_notification_inbox_dir() -> Option<std::path::PathBuf> {
    if let Some(path) = jcode_env::var_os("JCODE_MACOS_NOTIFICATION_INBOX") {
        return Some(path.into());
    }
    match crate::storage::user_jcode_dir() {
        Ok(dir) => Some(dir.join("notifications").join("macos").join("inbox")),
        Err(error) => {
            logging::warn(&format!("macOS notification inbox unavailable: {error}"));
            None
        }
    }
}

/// Queue a turn notification for the bundled LSUIElement broker and wake it.
/// Returns false when the helper is unavailable so the caller can use its
/// terminal-native or `osascript` fallback.
pub fn send_macos_turn_notification(
    title: &str,
    subtitle: Option<&str>,
    body: &str,
    sound: Option<&str>,
) -> bool {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, subtitle, body, sound);
        false
    }

    #[cfg(target_os = "macos")]
    {
        let Some(app_path) = macos_notification_broker_app_path() else {
            return false;
        };
        let executable = app_path
            .join("Contents")
            .join("MacOS")
            .join(MACOS_NOTIFICATION_BROKER_EXECUTABLE);
        if !app_path.is_dir() || !executable.is_file() {
            return false;
        }

        let id = next_macos_notification_id();
        let envelope = MacosNotificationEnvelope {
            schema_version: MACOS_NOTIFICATION_SCHEMA_VERSION,
            notification_id: id.clone(),
            title: title.to_string(),
            subtitle: subtitle
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string),
            body: body.to_string(),
            sound: sound
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string),
            origin: MacosNotificationOrigin::detect(),
        };
        let queued_path = match enqueue_macos_notification(&envelope) {
            Ok(path) => path,
            Err(error) => {
                logging::warn(&format!("failed to queue macOS notification: {error}"));
                return false;
            }
        };

        match jcode_env::command("/usr/bin/open")
            .arg("-gj")
            .arg(&app_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(child) => {
                reap_notification_child(child);
                true
            }
            Err(error) => {
                // The caller will send a fallback, so remove this payload rather
                // than deliver a duplicate after a later successful launch.
                let _ = std::fs::remove_file(queued_path);
                logging::warn(&format!(
                    "failed to launch macOS notification broker: {error}"
                ));
                false
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn next_macos_notification_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "jcode-turn-{timestamp}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(target_os = "macos")]
fn enqueue_macos_notification(
    envelope: &MacosNotificationEnvelope,
) -> anyhow::Result<std::path::PathBuf> {
    use std::io::Write as _;

    let inbox = macos_notification_inbox_dir()
        .ok_or_else(|| anyhow::anyhow!("could not determine notification inbox"))?;
    std::fs::create_dir_all(&inbox)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&inbox, std::fs::Permissions::from_mode(0o700))?;
    }

    let final_path = inbox.join(format!("{}.json", envelope.notification_id));
    let temporary_path = inbox.join(format!(".{}.tmp", envelope.notification_id));
    let bytes = serde_json::to_vec(envelope)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary_path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    std::fs::rename(&temporary_path, &final_path)?;
    Ok(final_path)
}

fn reap_notification_child(mut child: std::process::Child) {
    let _ = std::thread::Builder::new()
        .name("jcode-notification-child".to_string())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// Build the process invocation used when a broker notification is clicked.
/// Kept pure so routing and escaping are fully testable on non-macOS builders.
pub fn macos_notification_activation_command(
    origin: &MacosNotificationOrigin,
) -> Option<(String, Vec<String>)> {
    fn applescript_string(value: &str) -> String {
        value.replace('\\', "\\\\").replace('"', "\\\"")
    }

    match origin.terminal {
        MacosTerminalKind::AppleTerminal => {
            let tty = origin.tty.as_deref().filter(|value| valid_tty(value));
            let script = if let Some(tty) = tty {
                format!(
                    "tell application \"Terminal\"\nrepeat with w in windows\nrepeat with t in tabs of w\nif tty of t is \"{}\" then\nset selected tab of w to t\nset frontmost of w to true\nactivate\nreturn\nend if\nend repeat\nend repeat\nactivate\nend tell",
                    applescript_string(tty)
                )
            } else {
                "tell application \"Terminal\" to activate".to_string()
            };
            Some((
                "/usr/bin/osascript".to_string(),
                vec!["-e".to_string(), script],
            ))
        }
        MacosTerminalKind::Iterm2 => {
            let tty = origin.tty.as_deref().filter(|value| valid_tty(value));
            let script = if let Some(tty) = tty {
                format!(
                    "tell application \"iTerm2\"\nrepeat with w in windows\nrepeat with t in tabs of w\nrepeat with s in sessions of t\nif tty of s is \"{}\" then\nselect s\nselect t\nactivate\nreturn\nend if\nend repeat\nend repeat\nend repeat\nactivate\nend tell",
                    applescript_string(tty)
                )
            } else {
                "tell application \"iTerm2\" to activate".to_string()
            };
            Some((
                "/usr/bin/osascript".to_string(),
                vec!["-e".to_string(), script],
            ))
        }
        MacosTerminalKind::Ghostty => Some((
            "/usr/bin/open".to_string(),
            vec![
                "-b".to_string(),
                origin
                    .bundle_id
                    .as_deref()
                    .filter(|value| *value == "com.mitchellh.ghostty")
                    .unwrap_or("com.mitchellh.ghostty")
                    .to_string(),
            ],
        )),
        MacosTerminalKind::Unknown => origin.bundle_id.as_deref().and_then(|bundle_id| {
            let safe = bundle_id.len() <= 255
                && bundle_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
            safe.then(|| {
                (
                    "/usr/bin/open".to_string(),
                    vec!["-b".to_string(), bundle_id.to_string()],
                )
            })
        }),
    }
}

/// Activate the recorded terminal route without blocking the notification
/// delegate's main run loop.
pub fn activate_macos_notification_origin(origin: &MacosNotificationOrigin) {
    let Some((program, args)) = macos_notification_activation_command(origin) else {
        return;
    };
    if let Ok(child) = jcode_env::command(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        reap_notification_child(child);
    }
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;

#[cfg(all(test, target_os = "linux"))]
mod notification_process_tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/notification_reaping.rs"
    ));
}
