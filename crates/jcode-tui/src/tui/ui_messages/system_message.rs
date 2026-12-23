// Purpose: Render system messages, login progress and launch notices.
// Invariants: Hide OAuth details below the marker and keep plain reports verbatim.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/system_message.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/connection.rs
// ├── crates/jcode-tui/src/tui/ui_messages/kv_cache_footer.rs
// ├── crates/jcode-tui/src/tui/ui_messages/markdown_text.rs
// ├── crates/jcode-tui/src/tui/ui_messages/message_kinds.rs
// ├── crates/jcode-tui/src/tui/ui_messages/plain_output.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// └── crates/jcode-tui/src/tui/ui_messages/system_notice.rs
use super::*;

pub(crate) const OAUTH_LOGIN_DETAILS_MARKER: &str = "\n\n<!-- oauth-details -->\n\n";

/// Parse a compact OAuth/device sign-in markdown link line such as
/// `[Open Claude sign-in](https://...)` into `(label, url)`.
pub(crate) fn parse_oauth_sign_in_link(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (label, url_part) = rest.split_once("](")?;
    let url = url_part.strip_suffix(')')?;
    if label.starts_with("Open ") && label.ends_with(" sign-in") && !url.is_empty() {
        Some((label, url))
    } else {
        None
    }
}

/// Whether `msg` is a collapsible OAuth or device-code login progress card.
pub(crate) fn is_oauth_login_progress_card(msg: &DisplayMessage) -> bool {
    msg.role == "system"
        && msg.title.is_some()
        && jcode_tui_messages::parse_collapsible_swarm_content(&msg.content)
            .is_some_and(|parsed| parsed.body.contains(OAUTH_LOGIN_DETAILS_MARKER))
}

pub(crate) fn render_system_message(
    msg: &DisplayMessage,
    width: u16,
    _diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    if is_swarm_await_started(msg) {
        return Vec::new();
    }
    if let Some(lines) = todo_completion::render(msg, width, _diff_mode) {
        return lines;
    }
    if let Some(lines) = mcp_announcement::render(msg, width) {
        return lines;
    }
    if let Some(title) = msg.title.as_deref()
        && let Some(parsed) = jcode_tui_messages::parse_collapsible_swarm_content(&msg.content)
        && let Some((summary, details)) = parsed.body.split_once(OAUTH_LOGIN_DETAILS_MARKER)
    {
        let mut lines = vec![Line::from(Span::styled(
            title.to_string(),
            Style::default().fg(system_message_color()).bold(),
        ))];
        // Generic markdown links append the full destination visibly. Keep this
        // label short, and resolve its click from the owning message instead.
        for line in summary.lines() {
            if let Some((label, _url)) = parse_oauth_sign_in_link(line) {
                lines.push(Line::from(Span::styled(
                    label.to_string(),
                    Style::default().fg(super::accent_color()).underlined(),
                )));
            } else if let Some(rest) = line.strip_prefix("Code: ") {
                let mut parts = rest.splitn(2, "  ");
                let code = parts.next().unwrap_or(rest);
                let suffix = parts.next();
                let mut spans = vec![
                    Span::styled("Code: ", Style::default().fg(system_message_color())),
                    Span::styled(
                        code.to_string(),
                        Style::default().fg(super::accent_color()).bold(),
                    ),
                ];
                if let Some(extra) = suffix {
                    spans.push(Span::styled(
                        format!("  {extra}"),
                        Style::default().fg(system_message_color()),
                    ));
                }
                lines.push(Line::from(spans));
            } else {
                lines.push(Line::from(Span::styled(
                    line.to_string(),
                    Style::default().fg(system_message_color()),
                )));
            }
        }
        lines.push(Line::from(vec![
            Span::styled(
                "Full URL / details  ",
                Style::default().fg(system_message_color()),
            ),
            Span::styled(
                if parsed.expanded {
                    SWARM_COLLAPSE_BADGE
                } else {
                    SWARM_EXPAND_BADGE
                },
                Style::default().fg(system_message_color()).bold(),
            ),
        ]));
        if parsed.expanded {
            lines.extend(markdown::render_markdown_with_width(
                details,
                Some(width.max(1) as usize),
            ));
        }
        return markdown::wrap_lines(lines, width.max(1) as usize);
    }
    if let Some(lines) = render_scheduled_session_message(msg, width) {
        return lines;
    }
    if let Some(lines) = render_kv_cache_footer(msg, width) {
        return lines;
    }
    // Routine notices occupy one row regardless of compact_notifications.
    // Explicit reports and interactive prompts keep their full layout.
    if let Some(lines) = render_single_line_system_notice(msg, width) {
        return lines;
    }
    if let Some(title) = msg.title.as_deref()
        && title == "Connection"
    {
        return render_connection_system_message(msg, width);
    }

    if msg
        .content
        .starts_with("⚡ Server reload in progress - waiting for handoff")
        || msg.content.starts_with("⚡ Connection lost - retrying")
    {
        return render_connection_system_message(msg, width);
    }

    let centered = markdown::center_code_blocks();
    let wrap_width = centered_wrap_width(width.saturating_sub(4), centered, 96);
    let display_content = normalize_system_content_for_display(&msg.content);
    // Authored summaries that use markdown (bold/lists/headings/links) render as
    // markdown so they read cleanly. Plain status/help text keeps the original
    // line-oriented plaintext path, which preserves authored indentation and
    // wraps long lines to width: markdown parsing would otherwise strip leading
    // indentation and leave long paragraphs unwrapped (stretching edge to edge).
    // Either way, color is forced to the system color so output stays distinct.
    let mut lines = if content_has_markdown_formatting(&display_content) {
        // Keep single newlines as hard breaks rather than letting markdown
        // collapse them into one paragraph, then wrap to width so long lines
        // still respect the layout/gutters.
        let hard_broken = preserve_hard_line_breaks_for_markdown(&display_content);
        let rendered = markdown::render_markdown_with_width(&hard_broken, Some(wrap_width));
        markdown::wrap_lines(rendered, wrap_width)
    } else {
        render_plaintext_lines(&display_content, wrap_width)
    };
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    for line in &mut lines {
        for span in &mut line.spans {
            span.style.fg = Some(system_message_color());
        }
    }
    lines
}
