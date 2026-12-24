// Purpose: Collect added and deleted lines from tool output or tool input, with their file names.
// Invariants: Keep the source text after the sign unchanged.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_diff/change_counts.rs
// └── crates/jcode-tui/src/tui/ui_diff/tests.rs
use crate::{message::ToolCall, tui::ui::tools_ui};
use ratatui::prelude::*;

mod change_counts;
pub(super) use change_counts::diff_change_counts_for_tool;
#[cfg(test)]
use change_counts::diff_counts_from_apply_patch_input;

pub(super) fn diff_add_color() -> Color {
    Color::Rgb(100, 200, 100)
}

pub(super) fn diff_del_color() -> Color {
    Color::Rgb(200, 100, 100)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiffLineKind {
    Add,
    Del,
}

#[derive(Clone, Debug)]
pub(super) struct ParsedDiffLine {
    pub kind: DiffLineKind,
    pub prefix: String,
    pub content: String,
    pub file_path: Option<String>,
}

pub(super) fn generate_diff_lines_from_tool_input(tool: &ToolCall) -> Vec<ParsedDiffLine> {
    match tools_ui::edit_render_name(&tool.name, &tool.input) {
        "edit" => {
            let old = tool
                .input
                .get("old_string")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let new = tool
                .input
                .get("new_string")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            generate_diff_lines_from_strings(old, new)
        }
        "multiedit" => {
            let Some(edits) = tool.input.get("edits").and_then(|v| v.as_array()) else {
                return Vec::new();
            };
            let mut all_lines = Vec::new();
            for edit in edits {
                let old = edit
                    .get("old_string")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let new = edit
                    .get("new_string")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                all_lines.extend(generate_diff_lines_from_strings(old, new));
            }
            all_lines
        }
        "write" => {
            let content = tool
                .input
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            generate_diff_lines_from_strings("", content)
        }
        "patch" => {
            let patch_text = tool
                .input
                .get("patch_text")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            collect_diff_lines(patch_text)
        }
        "apply_patch" => {
            let patch_text = tool
                .input
                .get("patch_text")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            collect_diff_lines(patch_text)
        }
        _ => Vec::new(),
    }
}

fn generate_diff_lines_from_strings(old: &str, new: &str) -> Vec<ParsedDiffLine> {
    use similar::ChangeTag;

    let diff = similar::TextDiff::from_lines(old, new);
    let mut lines = Vec::new();

    for change in diff.iter_all_changes() {
        let value = change.value();
        let content = value
            .strip_suffix("\r\n")
            .or_else(|| value.strip_suffix('\n'))
            .unwrap_or(value);

        match change.tag() {
            ChangeTag::Delete => {
                lines.push(ParsedDiffLine {
                    kind: DiffLineKind::Del,
                    prefix: format!("{}- ", change.old_index().unwrap_or(0) + 1),
                    content: content.to_string(),
                    file_path: None,
                });
            }
            ChangeTag::Insert => {
                lines.push(ParsedDiffLine {
                    kind: DiffLineKind::Add,
                    prefix: format!("{}+ ", change.new_index().unwrap_or(0) + 1),
                    content: content.to_string(),
                    file_path: None,
                });
            }
            ChangeTag::Equal => {}
        }
    }

    lines
}

pub(super) fn collect_diff_lines(content: &str) -> Vec<ParsedDiffLine> {
    let (primary, attached) = split_attached_file_diff(content);
    let primary_lines = collect_diff_lines_from_slice(primary);
    if !primary_lines.is_empty() {
        return primary_lines;
    }
    if let Some(attached_diff) = attached {
        return collect_diff_lines_from_slice(attached_diff);
    }
    Vec::new()
}

fn split_attached_file_diff(content: &str) -> (&str, Option<&str>) {
    const MARKER: &str = "\n\nFile diff:\n```diff\n";
    if let Some(idx) = content.find(MARKER) {
        let before = &content[..idx];
        let rest = &content[idx + MARKER.len()..];
        let diff = rest.split_once("\n```").map(|(d, _)| d).unwrap_or(rest);
        return (before, Some(diff));
    }
    const LEADING_MARKER: &str = "File diff:\n```diff\n";
    if let Some(rest) = content.strip_prefix(LEADING_MARKER) {
        let diff = rest.split_once("\n```").map(|(d, _)| d).unwrap_or(rest);
        return ("", Some(diff));
    }
    (content, None)
}

fn collect_diff_lines_from_slice(content: &str) -> Vec<ParsedDiffLine> {
    let mut file_path = None;
    let mut lines = Vec::new();
    let mut in_envelope = false;
    let (mut old_left, mut new_left) = (0usize, 0usize);

    for raw_line in content.lines() {
        // In a hunk only the first character counts: a deleted "-- x" reads "--- x".
        if in_envelope || old_left > 0 || new_left > 0 {
            let sign = raw_line.chars().next().unwrap_or(' ');
            if matches!(sign, '+' | '-' | ' ') {
                if sign != '+' {
                    old_left = old_left.saturating_sub(1);
                }
                if sign != '-' {
                    new_left = new_left.saturating_sub(1);
                }
                if let Some(mut line) = parse_signed_line(raw_line) {
                    line.file_path = file_path.clone();
                    lines.push(line);
                }
                continue;
            }
        }
        if !raw_line.starts_with('\\') {
            (old_left, new_left) = hunk_line_counts(raw_line);
        }
        match raw_line.trim() {
            "*** Begin Patch" => in_envelope = true,
            "*** End Patch" => in_envelope = false,
            _ => {}
        }
        if let Some(path) = diff_file_path(raw_line) {
            file_path = Some(path);
            continue;
        }
        if let Some(mut line) = parse_diff_line(raw_line) {
            line.file_path = file_path.clone();
            lines.push(line);
        }
    }

    lines
}

/// Old and new line counts of a unified hunk header, zero for any other line.
fn hunk_line_counts(line: &str) -> (usize, usize) {
    let Some(ranges) = line.strip_prefix("@@ -") else {
        return (0, 0);
    };
    let mut counts = ranges.split_whitespace().map(|range| {
        range
            .split_once(',')
            .map_or(1, |(_, count)| count.parse().unwrap_or(0))
    });
    (counts.next().unwrap_or(0), counts.next().unwrap_or(0))
}

fn diff_file_path(raw_line: &str) -> Option<String> {
    let trimmed = raw_line.trim();
    if let Some(path) = trimmed
        .strip_prefix("*** Add File: ")
        .or_else(|| trimmed.strip_prefix("*** Update File: "))
        .or_else(|| trimmed.strip_prefix("*** Delete File: "))
    {
        return non_empty_diff_path(path);
    }

    if let Some(path) = trimmed.strip_prefix("+++ ") {
        return unified_diff_path(path);
    }
    if let Some(path) = trimmed.strip_prefix("--- ") {
        return unified_diff_path(path);
    }

    let status = trimmed
        .strip_prefix('✓')
        .or_else(|| trimmed.strip_prefix('✗'))?
        .trim_start();
    let (path, _) = status.split_once(": ")?;
    non_empty_diff_path(path)
}

fn unified_diff_path(raw_path: &str) -> Option<String> {
    let path = raw_path
        .split('\t')
        .next()
        .unwrap_or(raw_path)
        .split_whitespace()
        .next()
        .unwrap_or("");
    let path = path
        .strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path);
    non_empty_diff_path(path)
}

fn non_empty_diff_path(path: &str) -> Option<String> {
    let path = path.trim();
    (!path.is_empty() && path != "/dev/null").then(|| path.to_string())
}

fn parse_diff_line(raw_line: &str) -> Option<ParsedDiffLine> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed == "..." {
        return None;
    }
    if trimmed.starts_with("diff --git ")
        || trimmed.starts_with("index ")
        || trimmed.starts_with("--- ")
        || trimmed.starts_with("+++ ")
        || trimmed.starts_with("@@ ")
        || trimmed.starts_with("\\ No newline")
    {
        return None;
    }

    // Numbered summaries have one format space after the sign. Raw unified
    // diff lines have only a sign, so every following space belongs to source.
    // Strip presentation padding only before a numbered prefix, never content.
    let numbered = raw_line.trim_start();
    let digits = numbered.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        let rest = &numbered[digits..];
        let kind = if rest.starts_with("- ") {
            Some(DiffLineKind::Del)
        } else if rest.starts_with("+ ") {
            Some(DiffLineKind::Add)
        } else {
            None
        };
        if let Some(kind) = kind {
            return Some(ParsedDiffLine {
                kind,
                prefix: numbered[..digits + 2].to_string(),
                content: numbered[digits + 2..].to_string(),
                file_path: None,
            });
        }
    }

    parse_signed_line(raw_line)
}

fn parse_signed_line(raw_line: &str) -> Option<ParsedDiffLine> {
    if let Some(rest) = raw_line.strip_prefix('+') {
        return Some(ParsedDiffLine {
            kind: DiffLineKind::Add,
            prefix: "+".to_string(),
            content: rest.to_string(),
            file_path: None,
        });
    }
    if let Some(rest) = raw_line.strip_prefix('-') {
        return Some(ParsedDiffLine {
            kind: DiffLineKind::Del,
            prefix: "-".to_string(),
            content: rest.to_string(),
            file_path: None,
        });
    }

    None
}

pub(super) fn tint_span_with_diff_color(span: Span<'static>, diff_color: Color) -> Span<'static> {
    let (dr, dg, db) = match diff_color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(n) => super::color_support::indexed_to_rgb(n),
        _ => return span,
    };

    let fg = span.style.fg.unwrap_or(Color::White);
    let (sr, sg, sb) = match fg {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(n) => super::color_support::indexed_to_rgb(n),
        Color::White => (255, 255, 255),
        Color::Black => (0, 0, 0),
        _ => return span,
    };

    let blend = |s: u8, d: u8| -> u8 { ((s as u16 * 70 + d as u16 * 30) / 100) as u8 };

    let tinted = Color::Rgb(blend(sr, dr), blend(sg, dg), blend(sb, db));
    Span::styled(span.content, span.style.fg(tinted))
}

#[cfg(test)]
mod tests;
