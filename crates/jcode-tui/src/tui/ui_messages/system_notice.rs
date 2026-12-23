// Purpose: Clean emoji and render short system notices as one clipped row.
// Invariants: A notice takes one terminal row and keeps its raw content unchanged.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/system_notice.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/reload_notice.rs
// ├── crates/jcode-tui/src/tui/ui_messages/markdown_text.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
use super::*;

fn prefer_width_stable_system_glyphs() -> bool {
    jcode_env::var("TERM_PROGRAM").is_ok_and(|value| value.eq_ignore_ascii_case("kitty"))
        || jcode_env::var("TERM").is_ok_and(|value| value.to_ascii_lowercase().contains("kitty"))
}

pub(super) fn width_stable_system_title<'a>(normal: &'a str, stable: &'a str) -> &'a str {
    if prefer_width_stable_system_glyphs() {
        stable
    } else {
        normal
    }
}

pub(super) fn normalize_system_content_for_display(content: &str) -> Cow<'_, str> {
    // Emoji variation selectors (U+FE0F, as in "⚠️" or "ℹ️") make terminals
    // render the base glyph two cells wide while ratatui may count it as one.
    // That shifts the rest of the row and leaves stale cells behind (ghost
    // characters at the right edge) on later diff repaints. Render the plain
    // text-presentation glyph instead so widths always agree.
    let mut sanitized = strip_ansi_escape_sequences(content);
    if sanitized.contains('\u{FE0F}') {
        sanitized.retain(|ch| ch != '\u{FE0F}');
    }
    if !prefer_width_stable_system_glyphs() {
        return Cow::Owned(sanitized);
    }

    let normalized = sanitized
        .replace("⚡ ", "! ")
        .replace("⏳ ", "... ")
        .replace("⏰ ", "* ");
    Cow::Owned(normalized)
}

pub(super) fn render_single_line_system_notice(
    msg: &DisplayMessage,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    // Ordinary notices are always compact, not just plain one-line strings.
    // Keep deliberately requested reports, command output and login prompts
    // readable. Markdown or a newline alone is not a reason to expand a notice.
    if matches!(
        msg.title.as_deref(),
        Some("Skills" | "Context" | "Support" | "Cloud transfer" | "Todo completion" | "Rewind")
    ) || msg.content.starts_with("Shell command · ")
        || msg.content.starts_with("Authentication Status:")
        || (msg.content.contains('\n') && msg.content.contains("/cancel"))
    {
        return None;
    }
    if width == 0 {
        return Some(Vec::new());
    }

    let centered = markdown::center_code_blocks();
    let line_width = centered_wrap_width(width.saturating_sub(4), centered, 96);
    // Summarize internal recovery directives only for display. The stored
    // message and the model's instructions must retain their full semantics.
    let reload_summary: String;
    let content = if msg
        .content
        .starts_with("[auto] Your session was interrupted by a server reload")
    {
        "Server reloaded; resuming interrupted work."
    } else if ["Reload succeeded (", "Reload complete."]
        .iter()
        .any(|prefix| {
            msg.content
                .strip_prefix("[auto] ")
                .unwrap_or(&msg.content)
                .starts_with(prefix)
        })
    {
        reload_summary = reload_build_transition(&msg.content)
            .map(|(before, after)| {
                format!("Reload complete. Resuming your task. Build {before} → {after}")
            })
            .unwrap_or_else(|| "Reload complete. Resuming your task.".to_string());
        reload_summary.as_str()
    } else if msg.content.starts_with("Reload complete - continuing") {
        "Reload complete - continuing."
    } else if msg.content.starts_with("📡 Network appears offline") {
        "📡 Network appears offline - waiting to retry automatically."
    } else if msg.content.starts_with("✓ Retrying continuation...") {
        "✓ Retrying continuation..."
    } else {
        &msg.content
    };
    let display_content = normalize_system_content_for_display(content);
    let plain = if content_has_markdown_formatting(&display_content) {
        markdown::render_markdown_with_width(&display_content, None)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        display_content.into_owned()
    };
    let compact = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let color = if msg.content.starts_with("⚠ File activity:")
        || msg.content.starts_with("⚠️ File activity:")
    {
        dim_color()
    } else {
        system_message_color()
    };
    // A trailing "· ~N tok" cost (e.g. late MCP tool announcements) is
    // colored by severity so context bloat stands out.
    let token_suffix = compact
        .rfind(" · ~")
        .map(|idx| (idx, &compact[idx + " · ~".len()..]))
        .and_then(|(idx, tail)| parse_approx_token_count(tail).map(|n| (idx, n)));
    let line = match token_suffix {
        Some((idx, tokens)) => Line::from(vec![
            Span::styled(compact[..idx + " · ".len()].to_string(), color),
            Span::styled(
                compact[idx + " · ".len()..].to_string(),
                Style::default().fg(token_cost_color(tokens)),
            ),
        ]),
        None => Line::from(Span::styled(compact.clone(), color)),
    };
    let mut lines = vec![super::truncate_line_with_ellipsis_to_width(
        &line, line_width,
    )];
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    for span in &mut lines[0].spans {
        let is_token = token_suffix.is_some()
            && span.content.starts_with('~')
            && span.content.ends_with(" tok");
        if !is_token {
            span.style.fg = Some(color);
        }
    }
    Some(lines)
}

/// Parse a `format_approx_token_count` string ("812 tok", "3.2k tok", "14k tok").
fn parse_approx_token_count(text: &str) -> Option<usize> {
    let number = text.trim().strip_suffix(" tok")?;
    if let Some(k) = number.strip_suffix('k') {
        let value: f64 = k.parse().ok()?;
        Some((value * 1000.0) as usize)
    } else {
        number.parse().ok()
    }
}

/// Severity color for injected context cost.
pub(super) fn token_cost_color(tokens: usize) -> Color {
    match tokens {
        0..=499 => todo_score_color(),
        500..=1_999 => todo_warning_color(),
        _ => todo_failure_color(),
    }
}
