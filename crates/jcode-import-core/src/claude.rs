// Purpose: Deserialize Claude Code indexes and messages, flatten tool result content and reconstruct message order from parent UUIDs.
// Invariants: Skip sidechains and nonconversation entries, bound parent walks with visited UUIDs and keep unknown blocks from dropping sibling text.
// Outbound module/file tree:
// crates/jcode-import-core/src/claude.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-import-core/src/claude.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-import-core/src/lib_tests.rs
// └── crates/jcode-import-core/tests/claude_adversarial.rs
use super::{clean_optional_text, extract_external_text_from_json, parse_rfc3339_string};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Entry in the Claude Code sessions-index.json file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIndexEntry {
    pub session_id: String,
    pub full_path: String,
    #[serde(default)]
    pub file_mtime: Option<u64>,
    #[serde(default)]
    pub first_prompt: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub message_count: Option<u32>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub modified: Option<String>,
    #[serde(default)]
    pub git_branch: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub is_sidechain: Option<bool>,
}

/// Claude Code sessions-index.json format.
#[derive(Debug, Deserialize)]
pub struct SessionsIndex {
    pub version: u32,
    pub entries: Vec<SessionIndexEntry>,
}

/// Info about a Claude Code session for listing.
#[derive(Debug, Clone)]
pub struct ClaudeCodeSessionInfo {
    pub session_id: String,
    pub first_prompt: String,
    pub summary: Option<String>,
    pub message_count: u32,
    pub created: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub project_path: Option<String>,
    pub full_path: String,
}

/// Entry in a Claude Code JSONL session file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCodeEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    pub uuid: Option<String>,
    pub parent_uuid: Option<String>,
    #[serde(rename = "sessionId")]
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub message: Option<ClaudeCodeMessage>,
    pub timestamp: Option<String>,
    #[serde(default)]
    pub is_sidechain: bool,
}

/// Message content in Claude Code format.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCodeMessage {
    pub role: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub content: ClaudeCodeContent,
}

/// Content can be either a plain string or array of blocks.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(untagged)]
pub enum ClaudeCodeContent {
    #[default]
    Empty,
    Text(String),
    Blocks(Vec<ClaudeCodeContentBlock>),
}

/// Individual content block in Claude Code format.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClaudeCodeContentBlock {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        #[serde(default)]
        #[serde(rename = "signature")]
        _signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        tool_use_id: String,
        // Claude Code (notably newer/macOS builds, observed on CLI v2.1.x)
        // sometimes writes `tool_result.content` as an array of content blocks
        // (e.g. `[{"type":"text","text":"..."}]` or `[{"type":"image",...}]`)
        // rather than a plain string. The previous `content: String` shape made
        // the *entire* JSONL entry fail to deserialize on the untagged
        // `ClaudeCodeContent` enum, so such messages were silently dropped on
        // import (real data loss). Accept string, null, and array forms.
        #[serde(default, deserialize_with = "deserialize_tool_result_content")]
        content: String,
        #[serde(default)]
        is_error: Option<bool>,
    },
    #[serde(other)]
    Unknown,
}

/// Deserialize a Claude Code `tool_result` content value that may be a plain
/// string, `null`, or an array of content blocks. The whole entry must keep
/// parsing (never get dropped) regardless of shape.
///
/// Array forms are flattened to their textual content. Crucially, `image`
/// blocks are reduced to a compact `[image]` placeholder rather than their
/// base64 payload: real sessions can carry hundreds of KiB of inline image
/// data per tool result, which would otherwise bloat the imported transcript
/// (and any downstream context) with unreadable base64 text.
fn deserialize_tool_result_content<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(tool_result_content_to_text(&value))
}

/// Convert a `tool_result` content value (string / null / array of blocks) to
/// plain text, replacing `image` blocks with a `[image]` placeholder.
fn tool_result_content_to_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => String::new(),
        serde_json::Value::Array(items) => {
            let mut parts: Vec<String> = Vec::new();
            for item in items {
                match item {
                    serde_json::Value::String(text) if !text.trim().is_empty() => {
                        parts.push(text.trim().to_string());
                    }
                    serde_json::Value::Object(map) => {
                        if map.get("type").and_then(|v| v.as_str()) == Some("image") {
                            parts.push("[image]".to_string());
                        } else if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                            if !text.trim().is_empty() {
                                parts.push(text.trim().to_string());
                            }
                        } else if let Some(content) = map.get("content").and_then(|v| v.as_str())
                            && !content.trim().is_empty()
                        {
                            parts.push(content.trim().to_string());
                        }
                    }
                    _ => {}
                }
            }
            parts.join("\n")
        }
        // Defensive: an unexpected scalar/object shape still yields readable
        // text instead of dropping the message.
        other => extract_external_text_from_json(other, true),
    }
}

pub fn resolve_claude_session_path(
    project_dir: &Path,
    entry: &SessionIndexEntry,
) -> Option<PathBuf> {
    let indexed_path = PathBuf::from(&entry.full_path);
    let fallback_path = project_dir.join(format!("{}.jsonl", entry.session_id));
    if indexed_path.exists() {
        Some(indexed_path)
    } else if fallback_path.exists() {
        Some(fallback_path)
    } else {
        None
    }
}

pub fn claude_code_session_info_from_index(
    path: &Path,
    entry: &SessionIndexEntry,
) -> Option<ClaudeCodeSessionInfo> {
    let message_count = entry.message_count.filter(|count| *count > 0)?;
    let summary = clean_optional_text(entry.summary.clone());
    let first_prompt =
        clean_optional_text(entry.first_prompt.clone()).or_else(|| summary.clone())?;

    Some(ClaudeCodeSessionInfo {
        session_id: entry.session_id.clone(),
        first_prompt,
        summary,
        message_count,
        created: parse_rfc3339_string(entry.created.as_deref()),
        modified: parse_rfc3339_string(entry.modified.as_deref()),
        project_path: clean_optional_text(entry.project_path.clone()),
        full_path: path.to_string_lossy().to_string(),
    })
}

pub fn claude_text_from_content(content: &ClaudeCodeContent) -> Option<String> {
    match content {
        ClaudeCodeContent::Empty => None,
        ClaudeCodeContent::Text(text) => {
            let text = text.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        }
        ClaudeCodeContent::Blocks(blocks) => {
            let text = blocks
                .iter()
                .filter_map(|block| match block {
                    ClaudeCodeContentBlock::Text { text } => Some(text.trim()),
                    ClaudeCodeContentBlock::Thinking { thinking, .. } => Some(thinking.trim()),
                    ClaudeCodeContentBlock::ToolResult { content, .. } => Some(content.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if text.is_empty() { None } else { Some(text) }
        }
    }
}

pub fn ordered_claude_code_message_entries(entries: &[ClaudeCodeEntry]) -> Vec<&ClaudeCodeEntry> {
    let message_entries: Vec<&ClaudeCodeEntry> = entries
        .iter()
        .filter(|e| {
            (e.entry_type == "user" || e.entry_type == "assistant")
                && e.message.is_some()
                && !e.is_sidechain
        })
        .collect();

    let mut uuid_to_entry: HashMap<String, &ClaudeCodeEntry> = HashMap::new();
    for entry in &message_entries {
        if let Some(ref uuid) = entry.uuid {
            uuid_to_entry.insert(uuid.clone(), entry);
        }
    }

    let mut ordered_entries: Vec<&ClaudeCodeEntry> = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();

    let mut roots: Vec<&ClaudeCodeEntry> = message_entries
        .iter()
        .filter(|e| {
            e.parent_uuid
                .as_ref()
                .is_none_or(|parent| !uuid_to_entry.contains_key(parent))
        })
        .copied()
        .collect();

    // Multiple roots occur when a session's parent chain is broken (e.g. a
    // resumed/forked transcript whose first assistant entry references a
    // parent that lives in another file). Without a tiebreak the roots would
    // be walked in raw file order, which can place a later reply before the
    // prompt it answers (observed on real data: an "assistant" error emitted
    // before its "user" prompt). Order roots by timestamp so the reconstructed
    // transcript stays chronological; entries without a timestamp keep their
    // relative file order behind timestamped ones.
    roots.sort_by(|a, b| {
        let a_ts = parse_rfc3339_string(a.timestamp.as_deref());
        let b_ts = parse_rfc3339_string(b.timestamp.as_deref());
        match (a_ts, b_ts) {
            (Some(a_ts), Some(b_ts)) => a_ts.cmp(&b_ts),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });

    for root in roots {
        let mut current = root;
        loop {
            if let Some(ref uuid) = current.uuid {
                if visited.contains(uuid) {
                    break;
                }
                visited.insert(uuid.clone());
            }
            ordered_entries.push(current);

            let next = message_entries.iter().find(|e| {
                e.parent_uuid.as_ref() == current.uuid.as_ref()
                    && e.uuid
                        .as_ref()
                        .map(|u| !visited.contains(u))
                        .unwrap_or(true)
            });

            match next {
                Some(n) => current = n,
                None => break,
            }
        }
    }

    for entry in message_entries {
        if entry
            .uuid
            .as_ref()
            .map(|uuid| visited.contains(uuid))
            .unwrap_or(false)
        {
            continue;
        }
        ordered_entries.push(entry);
    }

    ordered_entries
}
