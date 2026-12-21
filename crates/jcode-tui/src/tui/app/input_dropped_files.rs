// Purpose: Parse quoted, escaped and file URL drops and format paths for insertion.
// Invariants: Prefer an existing literal filename and never resolve remote SSH paths on the client.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/inline_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// └── crates/jcode-tui/src/tui/app/input/submission.rs
use super::*;
use crate::message::video;
use std::path::Path;

fn format_dropped_path(path: &Path, quote_for_batch: bool) -> String {
    let value = path.to_string_lossy();
    if quote_for_batch
        && value
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '\\' | '\'' | '"'))
    {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.into_owned()
    }
}

fn load_attachment(path: &Path) -> Result<Option<(String, String)>> {
    if video::media_type(path).is_some() {
        return video::load(path).map(Some);
    }
    Ok(
        paste_guard::load_dropped_image(path).map(|(media_type, bytes)| {
            (
                media_type,
                base64::engine::general_purpose::STANDARD.encode(bytes),
            )
        }),
    )
}

pub(super) struct DroppedFiles {
    /// Formatted file paths in drop order; `None` marks the next attachment.
    parts: Vec<Option<String>>,
    pub attachments: Vec<(String, String)>,
    files: usize,
    error: Option<String>,
}

impl DroppedFiles {
    /// `offset` is the number of attachments already in the composer: a drop
    /// that joins them quotes its paths like a multi-file drop.
    pub fn parse(text: &str, offset: usize) -> Option<Self> {
        // The shared path parser refuses SSH before it even stats a path.
        let paths = parse_dropped_paths(text)?;
        let mut attachments = Vec::new();
        let mut parts = Vec::with_capacity(paths.len());
        let mut error = None;
        for path in &paths {
            match load_attachment(path) {
                Ok(Some(payload)) => {
                    parts.push(None);
                    attachments.push(payload);
                    continue;
                }
                Ok(None) => {}
                Err(reason) => {
                    error = Some(format!("Video not attached. Kept file path. {reason}"))
                }
            }
            parts.push(Some(format_dropped_path(
                path,
                paths.len() > 1 || offset > 0,
            )));
        }
        // A regular file followed by an attachment is a prompt, not a slash
        // command or a shell command, including when queued with Ctrl+Enter.
        if !attachments.is_empty()
            && let Some(Some(first)) = parts.first_mut()
            && first.starts_with(['/', '!'])
        {
            first.insert(0, '"');
            first.push('"');
        }
        let files = paths.len() - attachments.len();
        Some(Self {
            parts,
            attachments,
            files,
            error,
        })
    }

    /// True when the drop holds only files already spelled exactly as `text`.
    fn unchanged(&self, text: &str) -> bool {
        let paths: Vec<_> = self.parts.iter().flatten().map(String::as_str).collect();
        self.attachments.is_empty() && paths.join(" ") == text
    }

    fn notice(&self) -> String {
        self.error.clone().unwrap_or_else(|| {
            let summary = attachment::summary(
                self.attachments.iter().map(|(mime, _)| mime.as_str()),
                self.files,
            );
            format!("Dropped {summary}")
        })
    }

    /// Paste at the caret. Each attachment becomes an owned marker span via
    /// `attach_image`, so literal marker text never claims a payload.
    pub fn insert(self, app: &mut App) {
        let notice = self.notice();
        let mut attachments = self.attachments.into_iter();
        for (index, part) in self.parts.into_iter().enumerate() {
            if index > 0 {
                insert_input_text(app, " ");
            }
            match part {
                Some(path) => insert_input_text(app, &path),
                None => {
                    if let Some((media_type, data)) = attachments.next() {
                        attach_image(app, media_type, data);
                    }
                }
            }
        }
        app.set_status_notice(notice);
    }

    /// Insert at the caret without recording undo steps; the caller records
    /// one for the whole promotion. Attachments get owned spans as above.
    fn splice(self, app: &mut App) {
        let mut attachments = self.attachments.into_iter();
        for (index, part) in self.parts.into_iter().enumerate() {
            if index > 0 {
                splice_text(app, " ", None);
            }
            let (text, number) = match part {
                Some(path) => (path, None),
                None => {
                    let Some(payload) = attachments.next() else {
                        continue;
                    };
                    let marker = attachment::marker(&payload.0, app.pending_images.len() + 1);
                    app.pending_images.push(payload);
                    (marker, Some(app.pending_images.len()))
                }
            };
            splice_text(app, &text, number);
        }
    }
}

fn splice_text(app: &mut App, text: &str, number: Option<usize>) {
    let at = app.cursor_pos;
    app.input.insert_str(at, text);
    app.cursor_pos += text.len();
    app.input_images_inserted(at, text.len(), number);
}

/// Some terminals type a multi-file drop one character at a time. A previous
/// path may already have been promoted. Only skip a prefix of owned attachment
/// markers, never literal marker text or file names embedded in prose.
pub(super) fn promote_paths(app: &mut App, submitting: bool) -> bool {
    // Valid owned spans are ordered and disjoint after this call.
    app.ensure_input_image_markers();
    let mut start = 0;
    for &(at, end, _) in &app.input_image_markers.spans {
        if !app.input[start..at].trim().is_empty() {
            break;
        }
        start = end;
    }
    let start = app.input.len() - app.input[start..].trim_start().len();
    let suffix = &app.input[start..];
    if suffix.is_empty() {
        return false;
    }
    let Some(drop) = DroppedFiles::parse(suffix, app.pending_images.len()) else {
        return false;
    };
    // Quoting in partial key streams must survive until the entire drop is
    // received, otherwise spaces in a file name become ambiguous.
    if !submitting && drop.attachments.is_empty() {
        return false;
    }
    if drop.unchanged(suffix) {
        if let Some(error) = drop.error {
            app.set_status_notice(error);
        }
        return false;
    }
    let notice = drop.notice();
    app.remember_input_undo_state();
    app.remove_input_range(start, app.input.len());
    drop.splice(app);
    app.reset_tab_completion();
    crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(app);
    app.set_status_notice(notice);
    true
}

pub(in crate::tui::app) fn parse_dropped_paths(text: &str) -> Option<Vec<PathBuf>> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    let trimmed = text.trim();
    let literal_path = PathBuf::from(trimmed);
    if literal_path.is_file() {
        return Some(vec![literal_path]);
    }

    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut escaped = false;
    for ch in trimmed.chars() {
        if escaped {
            token.push(ch);
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if matches!(ch, '\'' | '"') {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            } else {
                token.push(ch);
            }
        } else if ch.is_whitespace() && quote.is_none() {
            if !token.is_empty() {
                tokens.push(std::mem::take(&mut token));
            }
        } else {
            token.push(ch);
        }
    }
    if escaped || quote.is_some() {
        return None;
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    if tokens.is_empty() {
        return None;
    }

    tokens
        .into_iter()
        .map(|token| {
            let path = if token.starts_with("file://") {
                url::Url::parse(&token).ok()?.to_file_path().ok()?
            } else {
                PathBuf::from(token)
            };
            path.is_file().then_some(path)
        })
        .collect()
}
