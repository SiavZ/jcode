// Purpose: Read recent Claude Code, Codex, Cursor, Pi and Jcode histories for local onboarding samples.
// Invariants: Bound file scans and parsing, exclude short or synthetic histories and favor harness diversity without writing sessions.
// Outbound module/file tree:
// crates/jcode-base/src/transcript_sample.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transcript_sample/tests.rs
// ├── crates/jcode-base/src/transcript_sample/turns.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/transcript_sample.rs
// ├── crates/jcode-base/src/lib.rs
// └── crates/jcode-base/src/transcript_sample/tests.rs
//! Read-only samples of recent transcripts from other coding harnesses.
//!
//! Desktop onboarding replays one behind its Continue button so the first chat
//! panel a user sees is their own work. Unlike `import`, nothing is saved,
//! copied, or sent anywhere. Files are only read.

use jcode_import_core::{
    ClaudeCodeContent, ClaudeCodeContentBlock, ClaudeCodeEntry, collect_recent_files_recursive,
    ordered_claude_code_message_entries,
};
use std::io::{BufRead, BufReader};
use std::path::Path;

mod turns;
pub use turns::SampleTurn;
use turns::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptSample {
    /// Harness the transcript came from, e.g. "Claude Code".
    pub source: &'static str,
    pub turns: Vec<SampleTurn>,
}

/// Enough back-and-forth to feel like a real session.
const MIN_TURNS: usize = 8;
/// A replay needs a few real prompts, not one prompt and a tool storm.
const MIN_USER_TURNS: usize = 2;
/// Recent files considered per harness. Bounded so onboarding stays fast on
/// large histories.
const SCAN_FILES: usize = 40;
/// Only the largest few recent files per harness are parsed. Size is a cheap
/// proxy for length, and parsing decides.
const PARSE_FILES: usize = 6;
const MAX_FILE_BYTES: u64 = 24 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    ClaudeCode,
    Codex,
    Cursor,
    Pi,
    Jcode,
}

impl Format {
    fn label(self) -> &'static str {
        match self {
            Format::ClaudeCode => "Claude Code",
            Format::Codex => "Codex",
            Format::Cursor => "Cursor",
            Format::Pi => "Pi",
            Format::Jcode => "Jcode",
        }
    }
}

/// The longest recent transcript from any harness on this machine, including
/// Jcode's own sessions. Nothing is written or sent.
pub fn recent_external_transcript() -> Option<TranscriptSample> {
    recent_external_transcripts(1).into_iter().next()
}

pub fn recent_external_transcript_in(home: &Path) -> Option<TranscriptSample> {
    recent_external_transcripts_in(home, 1).into_iter().next()
}

/// Up to `limit` of the longest recent transcripts across every harness on
/// this machine, longest first. Each harness with a real conversation gets a
/// slot before any harness gets a second, so a showcase spans the user's
/// tools rather than repeating one. Nothing is written or sent.
pub fn recent_external_transcripts(limit: usize) -> Vec<TranscriptSample> {
    crate::storage::user_home_path("")
        .map(|home| recent_external_transcripts_in(&home, limit))
        .unwrap_or_default()
}

pub fn recent_external_transcripts_in(home: &Path, limit: usize) -> Vec<TranscriptSample> {
    if limit == 0 {
        return Vec::new();
    }
    let mut parsed: Vec<(Parsed, std::time::SystemTime, Format)> = Vec::new();
    for (format, dir, extension) in [
        (Format::ClaudeCode, home.join(".claude/projects"), "jsonl"),
        (Format::Codex, home.join(".codex/sessions"), "jsonl"),
        (Format::Cursor, home.join(".cursor/projects"), "jsonl"),
        (Format::Pi, home.join(".pi/agent/sessions"), "jsonl"),
        (Format::Jcode, home.join(".jcode/sessions"), "json"),
    ] {
        let mut candidates: Vec<(u64, std::time::SystemTime, std::path::PathBuf)> = Vec::new();
        for path in collect_recent_files_recursive(&dir, extension, SCAN_FILES) {
            if format == Format::Cursor && !is_top_level_cursor_transcript(&path) {
                continue;
            }
            if format == Format::Jcode
                && !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("session_"))
            {
                continue;
            }
            let Ok(meta) = path.metadata() else { continue };
            if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            candidates.push((meta.len(), modified, path));
        }
        // Largest first per harness, so a huge Jcode history cannot crowd
        // every other tool out before parsing.
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        parsed.extend(candidates.into_iter().take(PARSE_FILES).filter_map(
            |(_, modified, path)| {
                let session = match format {
                    Format::ClaudeCode => claude_turns(&path),
                    Format::Codex => codex_turns(&path),
                    Format::Cursor => cursor_turns(&path),
                    Format::Pi => pi_turns(&path),
                    Format::Jcode => jcode_turns(&path),
                }?;
                (session.turns.len() >= MIN_TURNS && session.users >= MIN_USER_TURNS)
                    .then_some((session, modified, format))
            },
        ));
    }
    // Longest first. The replay is capped, the ranking is not.
    parsed.sort_by(|a, b| b.0.total.cmp(&a.0.total).then(b.1.cmp(&a.1)));
    let mut picked = Vec::with_capacity(limit);
    let mut rest = Vec::new();
    let mut seen = Vec::new();
    for (session, _, format) in parsed {
        let sample = TranscriptSample {
            source: format.label(),
            turns: session.turns,
        };
        if seen.contains(&format) {
            rest.push(sample);
        } else {
            seen.push(format);
            picked.push(sample);
        }
    }
    // The overall longest always leads. Other harnesses follow before any
    // harness repeats, then the remaining longest fill the showcase.
    picked.extend(rest);
    picked.truncate(limit);
    picked
}

/// Cursor nests subagent runs under `subagents/`. Only whole sessions replay.
fn is_top_level_cursor_transcript(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str() == "agent-transcripts")
        && !path
            .parent()
            .and_then(|dir| dir.file_name())
            .is_some_and(|name| name == "subagents")
}

fn claude_turns(path: &Path) -> Option<Parsed> {
    let file = std::fs::File::open(path).ok()?;
    let entries: Vec<ClaudeCodeEntry> = BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect();
    let mut parsed = Parsed::new();
    // Tool results arrive in the following user message, keyed by call id.
    let mut pending = Pending::default();
    for entry in ordered_claude_code_message_entries(&entries) {
        let Some(message) = &entry.message else {
            continue;
        };
        let user = message.role == "user";
        let blocks = match &message.content {
            ClaudeCodeContent::Empty => continue,
            ClaudeCodeContent::Text(text) => {
                vec![ClaudeCodeContentBlock::Text { text: text.clone() }]
            }
            ClaudeCodeContent::Blocks(blocks) => blocks.clone(),
        };
        for block in blocks {
            match block {
                ClaudeCodeContentBlock::Text { text } if !is_synthetic(&text) => {
                    parsed.push(text_turn(user, &text));
                }
                ClaudeCodeContentBlock::Thinking { thinking, .. }
                    if !thinking.trim().is_empty() =>
                {
                    parsed.push(SampleTurn::Reasoning(clip(&thinking, MAX_TEXT)));
                }
                ClaudeCodeContentBlock::ToolUse { id, name, input } => {
                    let index = parsed.push(SampleTurn::Tool {
                        name,
                        input: input.to_string(),
                        output: String::new(),
                    });
                    pending.add(Some(&id), index);
                }
                ClaudeCodeContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    if let Some(index) = pending.take(&tool_use_id) {
                        parsed.set_output(index, &content);
                    }
                }
                _ => {}
            }
        }
    }
    Some(parsed)
}

/// Cursor agent transcripts: one `{role, message: {content: [...]}}` per line.
fn cursor_turns(path: &Path) -> Option<Parsed> {
    let file = std::fs::File::open(path).ok()?;
    let mut parsed = Parsed::new();
    let mut pending = Pending::default();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let user = match value.get("role").and_then(|role| role.as_str()) {
            Some("user" | "human") => true,
            Some("assistant" | "model") => false,
            _ => continue,
        };
        let content = value
            .get("message")
            .and_then(|message| message.get("content"))
            .or_else(|| value.get("content"));
        anthropic_blocks(&mut parsed, &mut pending, user, content);
    }
    Some(parsed)
}

/// Pi sessions: `{type: "message", message: {role, content: [...]}}` lines,
/// with tool calls as `toolCall` blocks and results as `toolResult` messages.
fn pi_turns(path: &Path) -> Option<Parsed> {
    let file = std::fs::File::open(path).ok()?;
    let mut parsed = Parsed::new();
    let mut pending = Pending::default();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(|kind| kind.as_str()) != Some("message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let role = message
            .get("role")
            .and_then(|role| role.as_str())
            .unwrap_or("");
        let content = message.get("content");
        if role == "toolResult" {
            let id = message
                .get("toolCallId")
                .and_then(|id| id.as_str())
                .unwrap_or("");
            if let Some(index) = pending.take(id) {
                parsed.set_output(index, &result_text(content));
            }
            continue;
        }
        let user = match role {
            "user" => true,
            "assistant" => false,
            _ => continue,
        };
        let Some(serde_json::Value::Array(blocks)) = content else {
            anthropic_blocks(&mut parsed, &mut pending, user, content);
            continue;
        };
        for block in blocks {
            if block.get("type").and_then(|kind| kind.as_str()) == Some("toolCall") {
                let index = parsed.push(SampleTurn::Tool {
                    name: block
                        .get("name")
                        .and_then(|name| name.as_str())
                        .unwrap_or("tool")
                        .to_string(),
                    input: tool_args(block.get("arguments")),
                    output: String::new(),
                });
                pending.add(block.get("id").and_then(|id| id.as_str()), index);
            } else {
                anthropic_blocks(
                    &mut parsed,
                    &mut pending,
                    user,
                    Some(&serde_json::Value::Array(vec![block.clone()])),
                );
            }
        }
    }
    Some(parsed)
}

/// Jcode's own saved sessions. Debug, canary and child (subagent) sessions
/// are skipped, as are system-display messages such as session context.
fn jcode_turns(path: &Path) -> Option<Parsed> {
    let file = std::fs::File::open(path).ok()?;
    let session: serde_json::Value = serde_json::from_reader(BufReader::new(file)).ok()?;
    let flag = |key: &str| {
        session
            .get(key)
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    };
    if flag("is_debug")
        || flag("is_canary")
        || session.get("parent_id").is_some_and(|id| !id.is_null())
    {
        return None;
    }
    let mut parsed = Parsed::new();
    let mut pending = Pending::default();
    for message in session.get("messages")?.as_array()? {
        if message.get("display_role").and_then(|role| role.as_str()) == Some("system") {
            continue;
        }
        let user = match message.get("role").and_then(|role| role.as_str()) {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        anthropic_blocks(&mut parsed, &mut pending, user, message.get("content"));
    }
    Some(parsed)
}

/// Codex Desktop wraps shell calls as `tools.exec_command({"cmd": ...})`
/// scripts. Unwrap those, and turn other free-form input into a command so
/// the Desktop tool row has a readable summary.
fn codex_tool_input(raw: &str) -> String {
    if serde_json::from_str::<serde_json::Value>(raw).is_ok_and(|value| value.is_object()) {
        return raw.to_string();
    }
    let wrapped = raw
        .split_once("exec_command(")
        .and_then(|(_, rest)| rest.rfind('}').map(|end| &rest[..=end]))
        .and_then(|args| serde_json::from_str::<serde_json::Value>(args).ok())
        .and_then(|args| {
            args.get("cmd")
                .and_then(|cmd| cmd.as_str())
                .map(str::to_owned)
        });
    serde_json::json!({ "command": clip(&wrapped.unwrap_or_else(|| raw.to_string()), MAX_OUTPUT) })
        .to_string()
}

fn codex_turns(path: &Path) -> Option<Parsed> {
    let file = std::fs::File::open(path).ok()?;
    let mut parsed = Parsed::new();
    let mut pending = Pending::default();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(|kind| kind.as_str()) != Some("response_item") {
            continue;
        }
        let Some(item) = value.get("payload") else {
            continue;
        };
        match item
            .get("type")
            .and_then(|kind| kind.as_str())
            .unwrap_or("")
        {
            "message" => {
                let text = codex_text(item.get("content"));
                if is_synthetic(&text) {
                    continue;
                }
                match item.get("role").and_then(|role| role.as_str()) {
                    Some("user") => {
                        parsed.push(text_turn(true, &text));
                    }
                    Some("assistant") => {
                        parsed.push(text_turn(false, &text));
                    }
                    _ => {}
                }
            }
            "reasoning" => {
                let summary: Vec<&str> = item
                    .get("summary")
                    .and_then(|summary| summary.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part.get("text").and_then(|text| text.as_str()))
                    .collect();
                if !summary.is_empty() {
                    parsed.push(SampleTurn::Reasoning(clip(&summary.join("\n"), MAX_TEXT)));
                }
            }
            kind @ ("function_call" | "custom_tool_call") => {
                let name = item
                    .get("name")
                    .and_then(|name| name.as_str())
                    .unwrap_or("tool");
                let raw = item
                    .get(if kind == "function_call" {
                        "arguments"
                    } else {
                        "input"
                    })
                    .and_then(|input| input.as_str())
                    .unwrap_or("");
                let input = codex_tool_input(raw);
                let index = parsed.push(SampleTurn::Tool {
                    name: if name == "exec" || name == "shell" {
                        "bash".into()
                    } else {
                        name.into()
                    },
                    input,
                    output: String::new(),
                });
                pending.add(item.get("call_id").and_then(|id| id.as_str()), index);
            }
            "function_call_output" | "custom_tool_call_output" => {
                let call = item.get("call_id").and_then(|id| id.as_str()).unwrap_or("");
                let output = codex_text(item.get("output"));
                if let Some(index) = pending.take(call) {
                    parsed.set_output(index, &output);
                }
            }
            _ => {}
        }
    }
    Some(parsed)
}

#[cfg(test)]
mod tests;
