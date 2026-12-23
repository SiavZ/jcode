// Purpose: Detect markdown in system text and keep its line breaks.
// Invariants: Lists, headings, tables and fences keep their own line structure.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/markdown_text.rs
// └── none
use super::*;

/// Heuristic: does authored system content use markdown formatting that is
/// worth rendering (bold/italic, inline code, headings, lists, links,
/// blockquotes, fenced code, tables)?
///
/// Plain status/help text (no markdown) keeps the original plaintext path so
/// authored indentation is preserved and long lines wrap to width. We only opt
/// into markdown when a marker is actually present, which avoids regressing
/// indented/aligned output that markdown parsing would otherwise flatten.
pub(super) fn content_has_markdown_formatting(content: &str) -> bool {
    // Inline markers that can appear anywhere on a line.
    if content.contains("**")
        || content.contains("__")
        || content.contains('`')
        || content.contains("](")
    {
        return true;
    }
    // Block markers only count at the start of a (trimmed) line.
    content.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("# ")
            || trimmed.starts_with("## ")
            || trimmed.starts_with("### ")
            || trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("+ ")
            || trimmed.starts_with("> ")
            || trimmed.starts_with("```")
            || trimmed.starts_with("~~~")
            || trimmed.starts_with('|')
            || trimmed.split_once('.').is_some_and(|(num, rest)| {
                !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' ')
            })
    })
}

/// Convert single newlines in authored system content into markdown hard line
/// breaks (a trailing `  ` before the newline) so the renderer keeps each
/// source line on its own row instead of reflowing them into one paragraph.
///
/// Blank-line paragraph boundaries are left untouched, and lines that already
/// belong to block constructs (list items, headings, fenced code, blockquotes,
/// tables) are not given a hard break since markdown already breaks on them.
pub(super) fn preserve_hard_line_breaks_for_markdown(content: &str) -> Cow<'_, str> {
    if !content.contains('\n') {
        return Cow::Borrowed(content);
    }

    let lines: Vec<&str> = content.split('\n').collect();
    let mut out = String::with_capacity(content.len() + lines.len() * 2);
    let mut in_fence = false;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        out.push_str(line);

        let is_last = idx + 1 == lines.len();
        if is_last {
            continue;
        }
        let next = lines[idx + 1];
        let next_trimmed = next.trim_start();
        // Don't touch paragraph breaks (blank line follows), fenced code, or the
        // current/next line being a markdown block construct that already forces
        // its own line.
        let current_blank = line.trim().is_empty();
        let next_blank = next.trim().is_empty();
        let next_is_block = next_trimmed.starts_with('#')
            || next_trimmed.starts_with("- ")
            || next_trimmed.starts_with("* ")
            || next_trimmed.starts_with("+ ")
            || next_trimmed.starts_with("> ")
            || next_trimmed.starts_with('|')
            || next_trimmed
                .split_once('.')
                .is_some_and(|(num, _)| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()));
        if in_fence || current_blank || next_blank || next_is_block {
            out.push('\n');
        } else {
            // Hard break: two trailing spaces before the newline.
            out.push_str("  \n");
        }
    }
    Cow::Owned(out)
}
