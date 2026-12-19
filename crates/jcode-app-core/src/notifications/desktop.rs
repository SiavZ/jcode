// Purpose: Post local desktop notifications through Notification Center on macOS and notify-send on Linux, attributing macOS banners to the host terminal.
// Invariants: Never block the caller, reap notifier children on a background thread, escape AppleScript literals and treat a missing notifier as a skip.
// Outbound module/file tree:
// crates/jcode-app-core/src/notifications/desktop.rs
// ├── crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
use super::*;

/// Send a local desktop notification without blocking.
///
/// Uses Notification Center via `osascript` on macOS and `notify-send` on
/// Linux. The child process is reaped on a background thread; failures are
/// ignored (a missing notifier is not an error).
pub fn send_desktop_notification(title: &str, body: &str) {
    send_desktop_notification_rich(title, None, body, None);
}

/// Escape a string for embedding in an AppleScript double-quoted literal.
#[cfg(target_os = "macos")]
fn applescript_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Build the AppleScript that posts a Notification Center banner.
///
/// When `bundle_id` is set the `display notification` is wrapped in a
/// `tell application id` block so macOS attributes the banner to that app.
/// Clicking the banner then activates the terminal hosting the jcode session
/// instead of Script Editor, which owns bare `osascript` notifications.
#[cfg(target_os = "macos")]
pub(super) fn build_macos_notification_script(
    title: &str,
    subtitle: Option<&str>,
    body: &str,
    sound: Option<&str>,
    bundle_id: Option<&str>,
) -> String {
    let mut script = format!(
        "display notification \"{}\" with title \"{}\"",
        applescript_escape(body),
        applescript_escape(title)
    );
    if let Some(subtitle) = subtitle.filter(|s| !s.trim().is_empty()) {
        script.push_str(&format!(" subtitle \"{}\"", applescript_escape(subtitle)));
    }
    if let Some(sound) = sound.filter(|s| !s.trim().is_empty()) {
        script.push_str(&format!(" sound name \"{}\"", applescript_escape(sound)));
    }
    match bundle_id.filter(|id| !id.trim().is_empty()) {
        Some(bundle_id) => format!(
            "tell application id \"{}\" to {}",
            applescript_escape(bundle_id),
            script
        ),
        None => script,
    }
}

/// Map a terminal key from the terminal detector to its macOS bundle id.
#[cfg(target_os = "macos")]
fn macos_terminal_bundle_id(terminal: &str) -> Option<&'static str> {
    Some(match terminal {
        "handterm" => "com.jcode.handterm",
        "ghostty" => "com.mitchellh.ghostty",
        "kitty" => "net.kovidgoyal.kitty",
        "wezterm" => "com.github.wez.wezterm",
        "alacritty" => "org.alacritty",
        "iterm2" => "com.googlecode.iterm2",
        "terminal" => "com.apple.Terminal",
        _ => return None,
    })
}

/// Bundle identifier of the terminal app hosting this jcode process, if it can
/// be identified. Notifications posted via `tell application id "..."` are
/// attributed to that app, so clicking the banner activates the terminal
/// window with the session instead of Script Editor.
#[cfg(target_os = "macos")]
fn macos_host_terminal_bundle_id() -> Option<String> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let launching = jcode_env::var_os("__CFBundleIdentifier");
            resolve_macos_host_terminal_bundle_id(
                launching.as_deref().and_then(std::ffi::OsStr::to_str),
                jcode_base::terminal_launch::detected_resume_terminal().as_deref(),
            )
        })
        .clone()
}

/// Resolve the host terminal bundle id from the launching app's bundle id
/// (`__CFBundleIdentifier`, exported by every GUI-launched process) with the
/// terminal detector as the fallback. Split out from env access so it is
/// directly unit-testable.
#[cfg(target_os = "macos")]
pub(super) fn resolve_macos_host_terminal_bundle_id(
    launching_bundle_id: Option<&str>,
    detected_terminal: Option<&str>,
) -> Option<String> {
    // `osascript` run from a plain shell reports Script Editor's helper id,
    // which is exactly the attribution we are trying to avoid.
    if let Some(explicit) = launching_bundle_id
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "com.apple.Terminal.osascript")
    {
        return Some(explicit.to_string());
    }
    detected_terminal
        .and_then(macos_terminal_bundle_id)
        .map(str::to_string)
}

/// Send a local desktop notification with optional macOS subtitle and sound.
///
/// `subtitle` renders as a second bold line on macOS (ignored elsewhere).
/// `sound` is a Notification Center sound name such as "Glass" or "Ping"
/// (macOS only). Both are best-effort; a missing notifier is not an error.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn send_desktop_notification_rich(
    title: &str,
    subtitle: Option<&str>,
    body: &str,
    sound: Option<&str>,
) {
    #[cfg(target_os = "macos")]
    {
        let script = build_macos_notification_script(
            title,
            subtitle,
            body,
            sound,
            macos_host_terminal_bundle_id().as_deref(),
        );
        if let Ok(child) = jcode_env::command("osascript")
            .arg("-e")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            reap_notification_child(child);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(child) = jcode_env::command("notify-send")
            .arg("--app-name=jcode")
            .arg(title)
            .arg(body)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            reap_notification_child(child);
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop (notify-send)
// ---------------------------------------------------------------------------

#[cfg_attr(target_os = "macos", allow(unused_variables))]
pub(super) fn send_desktop(title: &str, body: &str, urgency: &str) {
    // On macOS notify-send does not exist; route through Notification Center.
    #[cfg(target_os = "macos")]
    {
        send_desktop_notification(title, body);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let result = jcode_env::command("notify-send")
            .arg("--app-name=jcode")
            .arg(format!("--urgency={}", urgency))
            .arg("--icon=dialog-information")
            .arg(title)
            .arg(body)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();

        match result {
            Ok(status) if status.success() => {
                logging::info(&format!("Desktop notification sent: {}", title));
            }
            Ok(status) => {
                logging::warn(&format!("notify-send exited with {}", status));
            }
            Err(e) => {
                // notify-send not available - not an error, just skip
                logging::info(&format!("notify-send unavailable: {}", e));
            }
        }
    }
}
