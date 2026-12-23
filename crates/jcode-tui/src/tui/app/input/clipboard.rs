// Purpose: Read text, files or image bytes asynchronously and publish a session-tagged result.
// Invariants: Preserve ordinary text and keep SSH clipboard paste independent of local path and URL probes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: arboard [runtime]
// ├── external: crossterm [runtime]
// ├── external: tokio [runtime]
// └── external: wl-paste [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard_paste_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/inline_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// └── crates/jcode-tui/src/tui/app/input/shortcuts.rs
use super::*;

pub(super) const READING_CLIPBOARD: &str = "Reading clipboard...";

pub(in crate::tui::app) fn paste_from_clipboard(app: &mut App) {
    app.set_status_notice(READING_CLIPBOARD);
    spawn_clipboard_paste(app, ClipboardPasteKind::Smart);
}

pub(super) fn is_clipboard_paste_shortcut(code: KeyCode, modifiers: KeyModifiers) -> bool {
    matches!(code, KeyCode::Char('v' | 'V'))
        && modifiers.intersects(
            KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::META,
        )
}

pub(super) fn active_clipboard_session_id(app: &App) -> String {
    app.active_client_session_id()
        .or(app.resume_session_id.as_deref())
        .unwrap_or(&app.remote_client_instance_id)
        .to_string()
}

pub(super) fn publish_clipboard_result(
    session_id: String,
    kind: ClipboardPasteKind,
    content: ClipboardPasteContent,
) {
    Bus::global().publish(BusEvent::ClipboardPasteCompleted(ClipboardPasteCompleted {
        session_id,
        kind,
        content,
    }));
}

fn spawn_clipboard_paste(app: &App, kind: ClipboardPasteKind) {
    let session_id = active_clipboard_session_id(app);
    spawn_blocking_or_thread(move || {
        let started = std::time::Instant::now();
        let content = read_clipboard_for_paste(&kind);
        crate::logging::info(&format!(
            "clipboard_paste: read {:?} in {}ms",
            std::mem::discriminant(&content),
            started.elapsed().as_millis()
        ));
        publish_clipboard_result(session_id, kind, content);
    });
}

pub(super) fn spawn_blocking_or_thread<F>(task: F)
where
    F: FnOnce() + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::spawn_blocking(task);
    } else {
        std::thread::spawn(task);
    }
}

fn read_clipboard_text() -> Option<String> {
    if jcode_env::var("WAYLAND_DISPLAY").is_ok() {
        match read_wayland_clipboard_text() {
            WaylandText::Text(text) => return Some(text),
            // wl-paste answered authoritatively: there is no text (e.g. an
            // image-only clipboard). Falling through to arboard here goes via
            // XWayland and can block for seconds waiting on a selection
            // conversion that never arrives, which made image paste slow.
            WaylandText::NoText => return None,
            WaylandText::Unavailable => {}
        }
    }

    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return None;
    };
    clipboard.get_text().ok()
}

enum WaylandText {
    Text(String),
    NoText,
    Unavailable,
}

fn read_wayland_clipboard_text() -> WaylandText {
    let Ok(types_output) = jcode_env::command("wl-paste").arg("--list-types").output() else {
        return WaylandText::Unavailable;
    };
    if !types_output.status.success() {
        return WaylandText::Unavailable;
    }

    let types = String::from_utf8_lossy(&types_output.stdout);
    let Some(wl_type) = preferred_wayland_text_type(&types) else {
        return WaylandText::NoText;
    };
    let Ok(output) = jcode_env::command("wl-paste")
        .args(["--type", wl_type, "--no-newline"])
        .output()
    else {
        return WaylandText::Unavailable;
    };
    if !output.status.success() {
        return WaylandText::Unavailable;
    }

    match String::from_utf8(output.stdout) {
        Ok(text) => WaylandText::Text(text),
        Err(_) => WaylandText::NoText,
    }
}

pub(super) fn preferred_wayland_text_type(types: &str) -> Option<&'static str> {
    let has_type = |needle: &str| types.lines().any(|line| line.trim() == needle);
    if has_type("text/plain;charset=utf-8") {
        Some("text/plain;charset=utf-8")
    } else if has_type("text/plain") {
        Some("text/plain")
    } else if has_type("UTF8_STRING") {
        Some("UTF8_STRING")
    } else if has_type("TEXT") {
        Some("TEXT")
    } else if has_type("STRING") {
        Some("STRING")
    } else if has_type("text/uri-list") {
        Some("text/uri-list")
    } else {
        None
    }
}

fn image_content(media_type: String, base64_data: String) -> ClipboardPasteContent {
    ClipboardPasteContent::Image {
        media_type,
        base64_data,
    }
}

pub(super) fn download_image_url_content(url: &str) -> Option<ClipboardPasteContent> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    super::super::download_image_url(url)
        .map(|(media_type, base64_data)| image_content(media_type, base64_data))
}

fn read_clipboard_for_paste(kind: &ClipboardPasteKind) -> ClipboardPasteContent {
    match kind {
        ClipboardPasteKind::Smart => {
            // Native-only reader first, so copied web text whose HTML carries
            // an <img> stays text. Only when the clipboard offers nothing else
            // fall back to the HTML <img> URL path (e.g. Discord on Wayland).
            match read_clipboard_for_paste_with_files(
                kind,
                read_clipboard_text,
                super::super::clipboard_image_native,
                download_image_url_content,
                read_clipboard_file_list,
            ) {
                // The HTML <img> fallback downloads a URL; never do that
                // implicitly over SSH (direct image-URL paste has the same rule).
                ClipboardPasteContent::Empty if !crate::tui::is_ssh_remote() => {
                    super::super::clipboard_image()
                        .map(|(media_type, base64_data)| image_content(media_type, base64_data))
                        .unwrap_or(ClipboardPasteContent::Empty)
                }
                content => content,
            }
        }
        _ => {
            // ImageOnly and ImageUrl can use full clipboard_image with HTML fallback
            read_clipboard_for_paste_with_files(
                kind,
                read_clipboard_text,
                super::super::clipboard_image,
                download_image_url_content,
                read_clipboard_file_list,
            )
        }
    }
}

/// True when clipboard text is just a reference to a picture: a single line
/// that is a local path, `file://` URL, or bare file name with an image
/// extension. Copying an image commonly leaves exactly this on the text
/// target alongside the image bytes. Web URLs are excluded: those go through
/// the explicit image-URL download path instead.
fn text_names_an_image(text: &str, copied_files: impl FnOnce() -> Vec<std::path::PathBuf>) -> bool {
    let text = text.trim();
    if text.contains('\n') || text.len() > 4096 {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return false;
    }
    let unquoted = text.trim_matches(['\'', '"']);
    let quoted = unquoted.len() != text.len();
    let path = unquoted
        .strip_prefix("file://")
        .or_else(|| unquoted.strip_prefix("FILE://"))
        .unwrap_or(unquoted);
    if !paste_guard::has_image_extension(std::path::Path::new(path)) {
        return false;
    }
    if !path.chars().any(char::is_whitespace) {
        return true;
    }
    if quoted && (path.starts_with('/') || path.starts_with("~/")) {
        return true;
    }
    if names_existing_file(path, jcode_env::home_dir(), std::env::current_dir().ok()) {
        return true;
    }
    copied_files()
        .iter()
        .any(|file| file.as_os_str() == path || file.file_name().is_some_and(|name| name == path))
}

pub(super) fn names_existing_file(
    path: &str,
    home: Option<std::path::PathBuf>,
    cwd: Option<std::path::PathBuf>,
) -> bool {
    let candidate = if let Some(rest) = path.strip_prefix("~/") {
        home.map(|home| home.join(rest))
    } else if std::path::Path::new(path).is_absolute() {
        Some(std::path::PathBuf::from(path))
    } else {
        cwd.map(|cwd| cwd.join(path))
    };
    candidate.is_some_and(|candidate| candidate.is_file())
}

fn read_clipboard_file_list() -> Vec<std::path::PathBuf> {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            crate::logging::info(&format!("clipboard unavailable for file list: {error}"));
            return Vec::new();
        }
    };
    match clipboard.get().file_list() {
        Ok(files) => files,
        Err(error) => {
            crate::logging::info(&format!("clipboard has no file list: {error}"));
            Vec::new()
        }
    }
}

#[cfg(test)]
pub(super) fn read_clipboard_for_paste_with<ReadText, ReadImage, DownloadImageUrl>(
    kind: &ClipboardPasteKind,
    read_text: ReadText,
    read_image: ReadImage,
    download_image_url: DownloadImageUrl,
) -> ClipboardPasteContent
where
    ReadText: FnMut() -> Option<String>,
    ReadImage: FnMut() -> Option<(String, String)>,
    DownloadImageUrl: FnMut(&str) -> Option<ClipboardPasteContent>,
{
    read_clipboard_for_paste_with_files(kind, read_text, read_image, download_image_url, Vec::new)
}

pub(super) fn read_clipboard_for_paste_with_files<ReadText, ReadImage, DownloadImageUrl>(
    kind: &ClipboardPasteKind,
    mut read_text: ReadText,
    mut read_image: ReadImage,
    mut download_image_url: DownloadImageUrl,
    copied_files: impl FnOnce() -> Vec<std::path::PathBuf>,
) -> ClipboardPasteContent
where
    ReadText: FnMut() -> Option<String>,
    ReadImage: FnMut() -> Option<(String, String)>,
    DownloadImageUrl: FnMut(&str) -> Option<ClipboardPasteContent>,
{
    match kind {
        ClipboardPasteKind::Smart => {
            // Read text first: it is cheap, and ordinary text pastes must not
            // wait on an image probe or be replaced by an image.
            let text = read_text().filter(|t| !t.trim().is_empty());
            // Copying a picture (Finder, Preview, screenshots, browsers) often
            // also puts its file name, path or file:// URL on the text target.
            // Only then, or when there is no text at all, probe for native
            // image bytes and prefer them. Image-only clipboards (especially
            // on Wayland/arboard) frequently expose an empty text target.
            // Native image targets are local even for an SSH-attached TUI.
            // Remote paths with no native bytes still fall back to text.
            let text_is_image_name = text
                .as_deref()
                .is_some_and(|text| text_names_an_image(text, copied_files));
            if (text.is_none() || text_is_image_name)
                && let Some((media_type, base64_data)) = read_image()
            {
                return image_content(media_type, base64_data);
            }
            if let Some(text) = text {
                if let Some(url) = super::super::extract_image_url(&text)
                    && let Some(content) = download_image_url(&url)
                {
                    return content;
                }
                return ClipboardPasteContent::Text(text);
            }
            ClipboardPasteContent::Empty
        }
        ClipboardPasteKind::ImageOnly => {
            if let Some((media_type, base64_data)) = read_image() {
                return image_content(media_type, base64_data);
            }
            if let Some(text) = read_text() {
                if let Some(url) = super::super::extract_image_url(&text) {
                    return download_image_url(&url).unwrap_or_else(|| {
                        ClipboardPasteContent::Error("Failed to download image".to_string())
                    });
                }
                return ClipboardPasteContent::Text(text);
            }
            ClipboardPasteContent::Empty
        }
        ClipboardPasteKind::ImageUrl { fallback_text } => {
            let Some(url) = fallback_text
                .as_deref()
                .and_then(super::super::extract_image_url)
            else {
                return ClipboardPasteContent::Empty;
            };
            download_image_url(&url).unwrap_or_else(|| {
                ClipboardPasteContent::Error("Failed to download image".to_string())
            })
        }
    }
}
