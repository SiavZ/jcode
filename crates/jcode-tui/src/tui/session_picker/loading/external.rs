// Purpose: Collect files in modification order, read bounded transcript tails and trim external preview messages.
// Invariants: Keep full modification precision for unbounded discovery, preserve tail truncation status and cap preview rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: serde_json [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_load.rs
use super::*;

/// Maximum number of trailing transcript messages loaded into the `/resume`
/// preview. Large enough that the preview scrolls back through a long session
/// like the live chat does, while bounding the one-off render on selection.
pub(in super::super) const PREVIEW_MESSAGE_LIMIT: usize = 400;

/// An external transcript preview plus search text classified by source.
pub(in super::super) struct ExternalPreview {
    pub messages: Vec<PreviewMessage>,
    pub search: SourceBuckets,
}

impl ExternalPreview {
    pub(super) fn new() -> Self {
        Self {
            messages: Vec::new(),
            search: SourceBuckets::default(),
        }
    }

    pub(super) fn non_empty(self) -> Option<Self> {
        (!self.messages.is_empty()).then_some(self)
    }
}

pub(super) fn collect_files_recursive(root: &Path, extension: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, extension, out);
            } else if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case(extension))
                .unwrap_or(false)
            {
                out.push(path);
            }
        }
    }

    let mut files = Vec::new();
    walk(root, extension, &mut files);
    files.sort_by(|a, b| {
        let a_time = std::fs::metadata(a).and_then(|meta| meta.modified()).ok();
        let b_time = std::fs::metadata(b).and_then(|meta| meta.modified()).ok();
        b_time.cmp(&a_time).then_with(|| b.cmp(a))
    });
    files
}

#[cfg(test)]
#[test]
fn bounded_discovery_breaks_second_ties_by_path_but_full_scan_keeps_precision() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let newer = root.join("a.jsonl");
    let older = root.join("z.jsonl");
    let time = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    File::create(&older).unwrap().set_modified(time).unwrap();
    File::create(&newer)
        .unwrap()
        .set_modified(time + Duration::from_millis(500))
        .unwrap();

    assert_eq!(
        collect_recent_files_recursive(root, "jsonl", 1),
        std::slice::from_ref(&older)
    );
    assert_eq!(collect_files_recursive(root, "jsonl"), [newer, older]);
}

/// Maximum number of bytes we read from the *tail* of an external transcript
/// (Codex / Claude Code) when building its preview. These JSONL transcripts can
/// be tens of MB, but the preview only ever shows the last ~20 messages, so
/// parsing the whole file on every selection change made arrow-key navigation
/// in the resume / onboarding picker lag badly (each load reparsed the entire
/// file on a fresh thread). Reading a bounded tail keeps each preview load to a
/// sub-millisecond seek + parse regardless of transcript size.
///
/// 512 KiB comfortably covers far more than 20 messages for normal transcripts
/// while bounding the worst case.
pub(super) const EXTERNAL_PREVIEW_TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// Read the trailing portion of a file as UTF-8 text, capped at
/// [`EXTERNAL_PREVIEW_TAIL_BYTES`]. When the file is larger than the cap we seek
/// to the tail and drop the (possibly partial) first line so we only ever parse
/// complete JSONL records. Returns `(text, truncated_from_head)` where
/// `truncated_from_head` indicates the head of the file was skipped.
pub(super) fn read_file_tail_text(path: &Path, max_bytes: u64) -> Option<(String, bool)> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let truncated = len > max_bytes;
    if truncated {
        file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut bytes = Vec::with_capacity(max_bytes.min(len) as usize);
    file.take(max_bytes).read_to_end(&mut bytes).ok()?;
    // Lossily decode: transcripts are UTF-8, but a tail seek can land mid
    // multi-byte sequence, and replacement chars are harmless for a preview.
    Some((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

pub(super) fn push_preview_message(preview: &mut Vec<PreviewMessage>, role: &str, content: String) {
    let content = content.trim();
    if content.is_empty() {
        return;
    }
    preview.push(PreviewMessage {
        role: role.to_string(),
        content: content.to_string(),
        tool_calls: Vec::new(),
        tool_data: None,
        duration_secs: None,
        title: None,
        timestamp: None,
    });
    if preview.len() > PREVIEW_MESSAGE_LIMIT {
        let drop_count = preview.len().saturating_sub(PREVIEW_MESSAGE_LIMIT);
        preview.drain(0..drop_count);
    }
}

pub(super) fn extract_text_from_value(value: &serde_json::Value) -> String {
    fn visit(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => {
                if !text.trim().is_empty() {
                    out.push(text.trim().to_string());
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    visit(item, out);
                }
            }
            serde_json::Value::Object(map) => {
                if let Some(text) = map.get("text").and_then(|v| v.as_str())
                    && !text.trim().is_empty()
                {
                    out.push(text.trim().to_string());
                }
                if let Some(text) = map.get("title").and_then(|v| v.as_str())
                    && !text.trim().is_empty()
                {
                    out.push(text.trim().to_string());
                }
                for value in map.values() {
                    visit(value, out);
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    visit(value, &mut out);
    out.join(" ")
}

pub(super) fn truncate_title_text(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "Untitled".to_string();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", truncated.trim_end())
}
