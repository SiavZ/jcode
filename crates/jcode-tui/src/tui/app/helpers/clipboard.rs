// Purpose: Copy text and images and decode or fetch image payloads for paste.
// Invariants: Prefer OSC 52 over SSH and native copy locally. Keep test capture isolated from system clipboards.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard_helper.rs
// ├── external: arboard [runtime]
// ├── external: base64 [runtime]
// ├── external: clipboard commands [runtime]
// └── external: image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/commit_log/controls.rs
// ├── crates/jcode-tui/src/tui/app/copy_chain_tests.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/overlays.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/tests/identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// └── crates/jcode-tui/src/tui/session_picker/keys.rs
#[cfg(not(any(test, windows, target_os = "macos")))]
use super::clipboard_helper;
#[cfg(test)]
thread_local! {
    /// Test-only clipboard sink.
    ///
    /// A headless CI runner has no Wayland socket, no X11 display, and a
    /// non-terminal stdout, so every real clipboard path correctly fails and
    /// `copy_to_clipboard` returns false. Tests that only care about shortcut
    /// wiring (does Alt+S reach the copy handler with the right text?) then fail
    /// for an environment reason rather than a code reason. Capturing into this
    /// sink lets those tests assert the wiring *and* the copied text without
    /// depending on a desktop session (refs #596).
    /// Per thread: libtest runs each test on its own thread, and a shared sink let
    /// one test's guard drop clear another test's captured copy.
    static TEST_CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Test-only: route clipboard writes into an in-process sink instead of the OS.
#[cfg(test)]
pub(crate) fn capture_clipboard_for_tests() {
    TEST_CLIPBOARD.with(|sink| *sink.borrow_mut() = Some(String::new()));
}

/// Test-only: the last text written while capture was enabled.
#[cfg(test)]
pub(crate) fn captured_clipboard_for_tests() -> Option<String> {
    TEST_CLIPBOARD.with(|sink| sink.borrow().clone())
}

/// Test-only: stop capturing and drop any captured text.
#[cfg(test)]
pub(crate) fn stop_capturing_clipboard_for_tests() {
    TEST_CLIPBOARD.with(|sink| *sink.borrow_mut() = None);
}

/// True when this process is running inside an SSH session, i.e. the user's
/// machine (and clipboard) is elsewhere. In that case the *local* clipboard
/// belongs to the server, and the only path to the user's clipboard is an
/// OSC 52 sequence emitted through the terminal (and forwarded by the SSH
/// client to the client-side terminal emulator).
#[cfg_attr(test, allow(dead_code))]
fn is_remote_ssh_session() -> bool {
    jcode_env::var("SSH_CONNECTION").is_ok() || jcode_env::var("SSH_TTY").is_ok()
}

/// Runs the session-appropriate copy chain and reports its outcome.
///
/// The *order* is the contract (it is what the original bug violated):
///
/// - **Remote (SSH) session**: OSC 52 runs first, because it is the only path
///   to the user's (client-side) clipboard, and the native server-side
///   clipboard (NSPasteboard / Win32) would otherwise succeed headless and
///   short-circuit the chain. The local clipboard is then also filled so
///   paste inside jcode keeps working. If OSC 52 is unavailable (e.g. stdout
///   is not a TTY), the local clipboard is still the fallback.
/// - **Local session**: the native clipboard is authoritative and OSC 52 only
///   runs if it fails (a working native clipboard must not emit terminal
///   escape sequences).
///
/// The writers are closures so the order can be unit-tested with stubs,
/// without touching any real clipboard.
pub(super) fn run_copy_chain(
    remote: bool,
    mut osc52: impl FnMut() -> bool,
    mut local: impl FnMut() -> bool,
) -> bool {
    if remote {
        if osc52() {
            // Keep the local clipboard in sync so paste inside jcode
            // (which reads the server-side clipboard) keeps working.
            let _ = local();
            return true;
        }
        // OSC 52 did not go through (e.g. stdout is not a TTY): still try the
        // local clipboard rather than failing outright.
        return local();
    }
    if local() {
        return true;
    }
    osc52()
}

#[cfg(not(test))]
fn copy_to_local_clipboard(text: &str) -> bool {
    #[cfg(windows)]
    {
        arboard::Clipboard::new()
            .and_then(|mut cb| cb.set_text(text.to_string()))
            .is_ok()
    }

    #[cfg(target_os = "macos")]
    {
        copy_to_local_macos_clipboard(text)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if clipboard_helper::copy_via_clipboard_helper("wl-copy", &[], text) {
            return true;
        }
        if clipboard_helper::copy_via_clipboard_helper("xclip", &["-selection", "clipboard"], text)
        {
            return true;
        }
        if clipboard_helper::copy_via_clipboard_helper("xsel", &["--clipboard", "--input"], text) {
            return true;
        }
        arboard::Clipboard::new()
            .and_then(|mut cb| cb.set_text(text.to_string()))
            .is_ok()
    }
}

#[cfg(all(not(test), target_os = "macos"))]
fn copy_to_local_macos_clipboard(text: &str) -> bool {
    if arboard::Clipboard::new()
        .and_then(|mut cb| cb.set_text(text.to_string()))
        .is_ok()
    {
        return true;
    }
    if let Ok(mut child) = jcode_env::command("pbcopy")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        use std::io::Write;
        if let Some(stdin) = child.stdin.as_mut()
            && stdin.write_all(text.as_bytes()).is_ok()
        {
            drop(child.stdin.take());
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

/// Copy text to clipboard.
///
/// The ordering contract lives in [`run_copy_chain`]: in a remote (SSH)
/// session OSC 52 is emitted first, because the platform-native clipboards
/// succeed even headless and would otherwise short-circuit the only path to
/// the user's own clipboard; the local clipboard is then also filled so
/// paste inside jcode keeps working. In a local session the native clipboard
/// is authoritative and OSC 52 is the final fallback (see
/// [`copy_to_local_clipboard`] for the per-platform native chain).
pub(crate) fn copy_to_clipboard(text: &str) -> bool {
    // Under test, never touch the OS clipboard. Beyond making results identical
    // on a desktop and a headless runner, the Linux path below spawns `wl-copy`,
    // which forks a clipboard server that does not exit; waiting on it hangs the
    // test binary indefinitely. Tests that assert copied text call
    // `capture_clipboard_for_tests` first and then read the sink; tests that
    // only assert "a copy happened" get a truthy result either way.
    //
    // The OS paths are cfg'd out (not merely skipped) so the test build does
    // not carry an unreachable tail after this block's `return`.
    #[cfg(test)]
    {
        TEST_CLIPBOARD.with(|sink| *sink.borrow_mut() = Some(text.to_string()));
        true
    }

    #[cfg(not(test))]
    {
        run_copy_chain(
            is_remote_ssh_session(),
            || copy_to_clipboard_osc52(text),
            || copy_to_local_clipboard(text),
        )
    }
}

/// Copy text to the clipboard using the OSC 52 terminal escape sequence.
#[cfg_attr(test, allow(dead_code))]
fn copy_to_clipboard_osc52(text: &str) -> bool {
    use base64::Engine as _;
    use std::io::{IsTerminal, Write};

    let mut out = std::io::stdout();
    if !out.is_terminal() {
        return false;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    // OSC 52: ESC ] 52 ; c ; <base64> BEL
    let seq = format!("\x1b]52;c;{}\x07", encoded);
    out.write_all(seq.as_bytes()).is_ok() && out.flush().is_ok()
}

pub(in crate::tui::app) fn copy_image_to_clipboard(media_type: &str, base64_data: &str) -> bool {
    use base64::Engine;
    use std::borrow::Cow;
    use std::io::Write;
    use std::process::Stdio;

    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(base64_data) else {
        return false;
    };
    // `wl-copy` keeps serving the selection after this function returns. A
    // short-lived arboard owner can disappear as soon as Clipboard is dropped.
    if jcode_env::var("WAYLAND_DISPLAY").is_ok()
        && let Ok(mut child) = jcode_env::command("wl-copy")
            .args(["--type", media_type])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    {
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(&bytes).is_ok());
        if wrote && child.wait().is_ok_and(|status| status.success()) {
            return true;
        }
    }
    let Ok(decoded) = image::load_from_memory_with_format(
        &bytes,
        match media_type {
            "image/jpeg" => image::ImageFormat::Jpeg,
            "image/gif" => image::ImageFormat::Gif,
            "image/webp" => image::ImageFormat::WebP,
            _ => image::ImageFormat::Png,
        },
    ) else {
        return false;
    };
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    arboard::Clipboard::new()
        .and_then(|mut clipboard| {
            clipboard.set_image(arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Owned(rgba.into_raw()),
            })
        })
        .is_ok()
}

/// Extract an image URL from text that looks like an HTML img tag or a bare image URL.
/// Returns the URL if found.
pub(in crate::tui::app) fn extract_image_url(text: &str) -> Option<String> {
    let trimmed = text.trim();

    // Check for <img src="..."> pattern (Discord web copies)
    if let Some(start) = trimmed.find("<img") {
        if let Some(src_start) = trimmed[start..].find("src=\"") {
            let url_start = start + src_start + 5;
            if let Some(url_end) = trimmed[url_start..].find('"') {
                let url = &trimmed[url_start..url_start + url_end];
                if url.starts_with("http") {
                    return Some(url.to_string());
                }
            }
        }
        if let Some(src_start) = trimmed[start..].find("src='") {
            let url_start = start + src_start + 5;
            if let Some(url_end) = trimmed[url_start..].find('\'') {
                let url = &trimmed[url_start..url_start + url_end];
                if url.starts_with("http") {
                    return Some(url.to_string());
                }
            }
        }
    }

    // Check for bare image URL
    if trimmed.starts_with("http")
        && (trimmed.contains(".png")
            || trimmed.contains(".jpg")
            || trimmed.contains(".jpeg")
            || trimmed.contains(".gif")
            || trimmed.contains(".webp"))
    {
        // Strip query params for extension check but return full URL
        return Some(trimmed.to_string());
    }

    None
}

/// Download an image from a URL and return (media_type, base64_data).
/// Uses curl for simplicity (available on all platforms).
pub(in crate::tui::app) fn download_image_url(url: &str) -> Option<(String, String)> {
    use base64::Engine;

    let output = jcode_env::command("curl")
        .args(["-sL", "--max-time", "10", "--max-filesize", "10000000", url])
        .output()
        .ok()?;

    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }

    // Detect image type from magic bytes
    let data = &output.stdout;
    let media_type = if data.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if data.starts_with(b"GIF8") {
        "image/gif"
    } else if data.starts_with(b"RIFF") && data.len() > 12 && &data[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return None;
    };

    let b64 = base64::engine::general_purpose::STANDARD.encode(data);
    Some((media_type.to_string(), b64))
}

/// Encode raw RGBA pixel data as PNG bytes.
pub(in crate::tui::app) fn encode_rgba_as_png(
    width: usize,
    height: usize,
    rgba: &[u8],
) -> Option<Vec<u8>> {
    use image::{ImageBuffer, RgbaImage};
    use std::io::Cursor;

    let img: RgbaImage = ImageBuffer::from_raw(width as u32, height as u32, rgba.to_vec())?;
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
        .ok()?;
    Some(buf)
}
