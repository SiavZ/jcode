// Purpose: Define common session records, scan transcript files and derive display text, titles and stable import identifiers.
// Invariants: Break recent-file ties by descending path, honor tool inclusion during text extraction and keep byte truncation on UTF-8 boundaries.
// Outbound module/file tree:
// crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-import-core/src/claude.rs
// ├── crates/jcode-import-core/src/cursor.rs
// ├── crates/jcode-import-core/src/lib_tests.rs
// ├── crates/jcode-import-core/src/loaders.rs
// ├── crates/jcode-import-core/src/repo_ranking.rs
// ├── crates/jcode-import-core/src/staging.rs
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import/content_conversion.rs
// ├── crates/jcode-base/src/import/discovery.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import/sqlite_resume_tests.rs
// ├── crates/jcode-base/src/import/transcript_tests.rs
// ├── crates/jcode-base/src/import/transcripts.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/transcript_sample.rs
// ├── crates/jcode-base/tests/claude_import_integration.rs
// ├── crates/jcode-import-core/src/claude.rs
// ├── crates/jcode-import-core/src/cursor.rs
// ├── crates/jcode-import-core/src/lib_tests.rs
// ├── crates/jcode-import-core/src/loaders.rs
// ├── crates/jcode-import-core/tests/claude_adversarial.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
#![deny(unsafe_code)]
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::File;
use std::path::{Path, PathBuf};

mod claude;
mod cursor;
mod loaders;
pub use claude::*;
pub use cursor::*;
pub use loaders::*;

pub mod repo_ranking;
pub mod staging;

pub type ImportCoreResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Truncate a string at a valid UTF-8 character boundary.
///
/// Returns a slice of at most `max_bytes` bytes, ending at a valid char
/// boundary so it never panics on multibyte input. This mirrors
/// `jcode_core::util::truncate_str`, duplicated here to keep this leaf crate
/// free of the heavier `jcode-core` dependency.
fn truncate_str(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub fn parse_rfc3339_string(value: Option<&str>) -> Option<DateTime<Utc>> {
    value
        .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn clean_optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

pub fn collect_files_recursive(root: &Path, extension: &str) -> Vec<PathBuf> {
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
    files.sort();
    files
}

/// Newest first by whole-second mtime, then descending path, including ties at the limit.
pub fn collect_recent_files_recursive(root: &Path, extension: &str, limit: usize) -> Vec<PathBuf> {
    fn modified_sort_key(path: &Path) -> u64 {
        path.metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
    }

    fn walk(
        dir: &Path,
        extension: &str,
        limit: usize,
        out: &mut BinaryHeap<Reverse<(u64, PathBuf)>>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, extension, limit, out);
            } else if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case(extension))
                .unwrap_or(false)
            {
                let key = (modified_sort_key(&path), path);
                if out.len() < limit {
                    out.push(Reverse(key));
                } else if out.peek().map(|smallest| key > smallest.0).unwrap_or(true) {
                    out.pop();
                    out.push(Reverse(key));
                }
            }
        }
    }

    if limit == 0 {
        return Vec::new();
    }

    let mut heap: BinaryHeap<Reverse<(u64, PathBuf)>> = BinaryHeap::new();
    walk(root, extension, limit, &mut heap);
    let mut files: Vec<(u64, PathBuf)> = heap.into_iter().map(|entry| entry.0).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    files.into_iter().map(|(_, path)| path).collect()
}

pub fn parse_rfc3339_json(value: Option<&serde_json::Value>) -> Option<DateTime<Utc>> {
    value
        .and_then(|v| v.as_str())
        .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn extract_external_text_from_json(value: &serde_json::Value, include_tools: bool) -> String {
    fn visit(value: &serde_json::Value, include_tools: bool, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) if !text.trim().is_empty() => {
                out.push(text.trim().to_string());
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    visit(item, include_tools, out);
                }
            }
            serde_json::Value::Object(map) => {
                let block_type = map.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                if !include_tools
                    && matches!(block_type, "tool_use" | "tool_result" | "function_call")
                {
                    return;
                }
                if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                    if !text.trim().is_empty() {
                        out.push(text.trim().to_string());
                    }
                } else if include_tools
                    && let Some(content) = map.get("content").and_then(|v| v.as_str())
                    && !content.trim().is_empty()
                {
                    out.push(content.trim().to_string());
                }
                for (key, nested) in map {
                    if matches!(key.as_str(), "type" | "text" | "content") {
                        continue;
                    }
                    visit(nested, include_tools, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    visit(value, include_tools, &mut out);
    out.join("\n")
}

/// Extract the textual body of an OpenCode message from its part files.
///
/// Modern OpenCode (Go storage, v1.x) stores message bodies in
/// `storage/part/<messageID>/*.json` rather than inline on the message JSON.
/// Each part has a `type` (`text`, `reasoning`, `tool`, `step-start`,
/// `step-finish`, ...). Plain `text` parts are always included; reasoning and
/// tool input/output are included only when `include_tools` is set.
pub fn extract_opencode_part_text(
    parts_base: &Path,
    message_id: &str,
    include_tools: bool,
) -> String {
    let message_parts = parts_base.join(message_id);
    if !message_parts.exists() {
        return String::new();
    }
    let mut out: Vec<String> = Vec::new();
    for part_path in collect_files_recursive(&message_parts, "json") {
        let Ok(file) = File::open(&part_path) else {
            continue;
        };
        let Ok(part) = serde_json::from_reader::<_, serde_json::Value>(file) else {
            continue;
        };
        let part_type = part
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match part_type {
            "text" => {
                if let Some(text) = part.get("text").and_then(|v| v.as_str())
                    && !text.trim().is_empty()
                {
                    out.push(text.trim().to_string());
                }
            }
            "reasoning" if include_tools => {
                if let Some(text) = part.get("text").and_then(|v| v.as_str())
                    && !text.trim().is_empty()
                {
                    out.push(text.trim().to_string());
                }
            }
            "tool" if include_tools => {
                if let Some(state) = part.get("state") {
                    if let Some(input) = state.get("input") {
                        let input_text = extract_external_text_from_json(input, include_tools);
                        if !input_text.trim().is_empty() {
                            out.push(input_text.trim().to_string());
                        }
                    }
                    if let Some(output) = state.get("output").and_then(|v| v.as_str())
                        && !output.trim().is_empty()
                    {
                        out.push(output.trim().to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out.join("\n")
}

pub fn file_modified_datetime(path: &Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

#[derive(Debug, Clone)]
pub struct ExternalMessageRecord {
    pub role: String,
    pub text: String,
    pub timestamp: Option<DateTime<Utc>>,
    pub id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExternalSessionRecord {
    pub source: &'static str,
    pub session_id: String,
    pub short_name: Option<String>,
    pub title: Option<String>,
    pub working_dir: Option<String>,
    pub provider_key: Option<String>,
    pub model: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub path: PathBuf,
    pub messages: Vec<ExternalMessageRecord>,
}

pub fn truncate_title_text(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        format!(
            "{}…",
            trimmed
                .chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
        )
    }
}

pub fn extract_text_from_json_value(value: &serde_json::Value) -> String {
    fn visit(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) if !text.trim().is_empty() => {
                out.push(text.trim().to_string());
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    visit(item, out);
                }
            }
            serde_json::Value::Object(map) => {
                if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                    if !text.trim().is_empty() {
                        out.push(text.trim().to_string());
                    }
                    return;
                }
                if let Some(text) = map.get("title").and_then(|v| v.as_str())
                    && !text.trim().is_empty()
                {
                    out.push(text.trim().to_string());
                }
                for (key, nested) in map {
                    if key == "type" || key == "title" {
                        continue;
                    }
                    visit(nested, out);
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    visit(value, &mut out);
    out.join(" ")
}

pub fn truncate_title(s: &str) -> String {
    let trimmed = s.lines().next().unwrap_or_default().trim();
    const MAX_CHARS: usize = 80;
    if trimmed.chars().count() <= MAX_CHARS {
        trimmed.to_string()
    } else {
        let mut out = trimmed
            .chars()
            .take(MAX_CHARS.saturating_sub(3))
            .collect::<String>();
        out.push_str("...");
        out
    }
}

pub fn codex_title_candidate(text: &str) -> Option<String> {
    let cleaned = text.replace("<environment_context>", "");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.starts_with("# AGENTS.md instructions")
        || cleaned.starts_with("<permissions instructions>")
        || cleaned.contains("\n<INSTRUCTIONS>")
    {
        return None;
    }
    Some(truncate_title(cleaned))
}

/// Decide whether a Claude Code user message makes a good session title.
///
/// Claude Code injects synthetic "user" messages for slash commands, command
/// output, and local-command caveats (wrapped in tags like
/// `<local-command-caveat>`, `<command-name>`, `<local-command-stdout>`). Using
/// the raw first user message as the title surfaces this noise (observed on
/// real data: a session titled `<local-command-caveat>Caveat: ...`). Skip those
/// wrapper messages so the first *real* prompt becomes the title instead.
pub fn claude_title_candidate(text: &str) -> Option<String> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return None;
    }
    const WRAPPER_PREFIXES: [&str; 6] = [
        "<local-command-caveat>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<command-name>",
        "<command-message>",
        "<command-args>",
    ];
    if WRAPPER_PREFIXES
        .iter()
        .any(|prefix| cleaned.starts_with(prefix))
    {
        return None;
    }
    // Caveat blocks sometimes lead with stray whitespace/newlines before the
    // tag; catch those too without being so broad we drop legitimate prompts
    // that merely mention a command.
    if cleaned.contains("<local-command-caveat>")
        && cleaned.starts_with("Caveat: The messages below were generated")
    {
        return None;
    }
    Some(truncate_title(cleaned))
}

pub fn imported_claude_code_session_id(session_id: &str) -> String {
    format!("imported_cc_{}", session_id)
}

pub fn imported_codex_session_id(session_id: &str) -> String {
    format!("imported_codex_{}", session_id)
}

pub fn imported_opencode_session_id(session_id: &str) -> String {
    format!("imported_opencode_{}", session_id)
}

pub fn imported_pi_session_id(session_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(session_path.as_bytes());
    let digest = hasher.finalize();
    format!("imported_pi_{}", hex::encode(&digest[..8]))
}

pub fn imported_cursor_session_id(session_id: &str) -> String {
    format!("imported_cursor_{}", session_id)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
