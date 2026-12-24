// Purpose: Render collapsed and expanded notifications from swarm agents.
// Invariants: Badges stay clickable and match the state of the saved message.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_completion_lanes.rs
// └── crates/jcode-tui/src/tui/ui_messages_helpers_01.rs
use super::*;

pub(super) fn swarm_notification_style(title: Option<&str>) -> (&'static str, Color, Color) {
    match title.unwrap_or_default() {
        t if t.starts_with("DM from ") => ("✉", rgb(120, 180, 255), rgb(214, 232, 255)),
        t if t.starts_with('#') => ("#", rgb(90, 210, 200), rgb(214, 247, 244)),
        t if t.starts_with("Broadcast") => ("📣", rgb(255, 193, 94), rgb(255, 240, 214)),
        t if t.starts_with("Shared context") => ("🧠", rgb(120, 210, 160), rgb(221, 247, 232)),
        t if t.starts_with("File activity") => ("⚠", rgb(255, 160, 120), rgb(255, 228, 214)),
        t if t.starts_with("Task") => ("⚑", rgb(130, 184, 255), rgb(220, 236, 255)),
        // U+2261 IDENTICAL TO, not U+2630 TRIGRAM FOR HEAVEN: the trigram
        // changed from narrow to wide in Unicode 16, so terminals with newer
        // width tables (kitty >= 0.40) render it 2 cells wide while
        // unicode-width crates pinned to older Unicode call it 1. That one-cell
        // disagreement shears every row it appears on (issue seen 2026-07-02:
        // info-widget borders pushed off-screen). Stick to glyphs whose width
        // is stable across Unicode versions.
        t if t.starts_with("Plan") => ("≡", rgb(186, 139, 255), rgb(238, 228, 255)),
        _ => ("◦", rgb(160, 160, 180), rgb(225, 225, 235)),
    }
}

/// Trailing badge text appended to a collapsed swarm tldr line. Kept as
/// constants so click hit-testing and rendering stay in sync.
pub(crate) const SWARM_EXPAND_BADGE: &str = "⊞";
pub(crate) const SWARM_COLLAPSE_BADGE: &str = "⊟";
pub(crate) const SWARM_DIFF_EXPAND_BADGE: &str = "▸ diff";
pub(crate) const SWARM_DIFF_COLLAPSE_BADGE: &str = "▾ hide";
pub(super) const SWARM_AGENT_SNAPSHOT_TITLE: &str = "swarm-agent-snapshot";

/// Stable, theme-aware identity accent shared by every prose delivery from an
/// agent. Hash the memorable name, not the restart-specific storage ID or the
/// notification kind, so live, expanded and restored transcripts agree.
pub(super) fn swarm_agent_color(sender: &str) -> Color {
    use jcode_tui_style::{Role, role_color};
    const ACCENTS: [Role; 7] = [
        Role::Ai,
        Role::Warning,
        Role::System,
        Role::Accent,
        Role::User,
        Role::HeaderIcon,
        Role::Asap,
    ];
    let sender = sender.trim();
    let name = crate::id::extract_session_name(sender).unwrap_or(sender);
    let hash = name.bytes().fold(0x811c9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x01000193)
    });
    role_color(ACCENTS[hash as usize % ACCENTS.len()])
}

pub(super) struct CompactSwarmNotification<'a> {
    pub(super) sender: &'a str,
    pub(super) marker: String,
    pub(super) marker_before_icon: bool,
    pub(super) text_color: Color,
    pub(super) file_activity: bool,
}

pub(super) fn compact_swarm_notification(title: &str) -> Option<CompactSwarmNotification<'_>> {
    let (sender, marker, marker_before_icon, file_activity) =
        if let Some(sender) = title.strip_prefix("DM from ") {
            (sender, String::new(), false, false)
        } else if let Some(sender) = title.strip_prefix("Task · ") {
            (sender, String::new(), false, false)
        } else if let Some((channel, sender)) = title
            .strip_prefix('#')
            .and_then(|rest| rest.rsplit_once(" · "))
        {
            (sender, format!("#{channel} · "), false, false)
        } else if let Some(sender) = title.strip_prefix("Broadcast · ") {
            (sender, "📣 ".to_string(), false, false)
        } else if let Some(sender) = title.strip_prefix("Shared context · ") {
            (sender, "🧠 ".to_string(), false, false)
        } else if let Some(sender) = title.strip_prefix("File activity · ") {
            (sender, "✎ ".to_string(), false, true)
        } else if title == "File activity" {
            ("", "✎ ".to_string(), false, true)
        } else if let Some(sender) = title.strip_prefix("File conflict · ") {
            (sender, "⚠ ".to_string(), true, true)
        } else {
            let sender = title.strip_prefix("Swarm · ")?;
            (sender, String::new(), false, false)
        };
    let sender = sender.trim();
    let sender = crate::id::extract_session_name(sender).unwrap_or(sender);
    let text_color = if title.starts_with("File conflict") {
        rgb(255, 190, 150)
    } else if file_activity {
        dim_color()
    } else {
        swarm_agent_color(sender)
    };
    (!sender.is_empty() || title == "File activity").then_some(CompactSwarmNotification {
        sender,
        marker,
        marker_before_icon,
        text_color,
        file_activity,
    })
}

pub(crate) fn is_collapsed_agent_dm(msg: &DisplayMessage) -> bool {
    msg.effective_role() == "swarm"
        && msg
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("DM from "))
        && !jcode_tui_messages::parse_collapsible_swarm_content(&msg.content)
            .is_some_and(|parsed| parsed.expanded)
}

pub(crate) fn render_agent_dm_run(messages: &[DisplayMessage], width: u16) -> Line<'static> {
    let chrome = Style::default().fg(dim_color());
    let mut icons = Vec::new();
    let mut total_tokens = 0usize;
    for msg in messages {
        let Some(sender) = msg
            .title
            .as_deref()
            .and_then(|title| title.strip_prefix("DM from "))
        else {
            crate::logging::warn("Skipping malformed agent DM in compact message group");
            continue;
        };
        let sender = crate::id::extract_session_name(sender).unwrap_or(sender);
        icons.push(crate::id::session_icon(sender));
        total_tokens = total_tokens.saturating_add(swarm_notification_token_count(&msg.content));
    }
    let label = if icons.len() == 1 { "DM" } else { "DMs" };
    let prefix = Line::from(Span::styled(
        format!("{label} · {} · ", icons.join(" ")),
        chrome,
    ));
    let badge = token_badge_for_count(total_tokens);
    let suffix = vec![
        Span::styled(badge.label, Style::default().fg(badge.color)),
        Span::styled(format!(" {SWARM_EXPAND_BADGE}"), chrome),
    ];
    let max_width = centered_wrap_width(width, markdown::center_code_blocks(), 96);
    let suffix_width = suffix
        .iter()
        .map(|span| span.content.width())
        .sum::<usize>();
    let mut line = if prefix.width() + suffix_width <= max_width {
        prefix
    } else {
        super::truncate_line_with_ellipsis_to_width(&prefix, max_width.saturating_sub(suffix_width))
    };
    line.spans.extend(suffix);
    let mut lines = vec![super::truncate_line_with_ellipsis_to_width(
        &line, max_width,
    )];
    if markdown::center_code_blocks() {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines.remove(0)
}

pub(super) fn render_compact_agent_notification(
    title: &str,
    content: &str,
    since_last_secs: Option<f32>,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    let notification = compact_swarm_notification(title)?;
    if width == 0 {
        return Some(Vec::new());
    }
    let icon = if notification.sender.is_empty() {
        String::new()
    } else {
        format!("{} ", crate::id::session_icon(notification.sender))
    };
    // Plain (legacy or unencoded) long content renders as a collapsed preview
    // too, so nothing agent-authored is ever dumped inline by default.
    let normalized = jcode_tui_messages::collapse_long_swarm_content(content);
    let collapsible = jcode_tui_messages::parse_collapsible_swarm_content(&normalized);
    let (body, badge) = match collapsible {
        Some(parsed) if parsed.expanded => (
            format!("{}\n{}", parsed.tldr, parsed.body.trim()),
            Some(if notification.file_activity {
                SWARM_DIFF_COLLAPSE_BADGE
            } else {
                SWARM_COLLAPSE_BADGE
            }),
        ),
        Some(parsed) => (
            parsed.tldr.to_string(),
            Some(if notification.file_activity {
                SWARM_DIFF_EXPAND_BADGE
            } else {
                SWARM_EXPAND_BADGE
            }),
        ),
        None => (content.trim().to_string(), None),
    };
    let body = if title.starts_with("Shared context · ") {
        body.replace(" = ", " · ")
    } else {
        body
    };
    let text_color = notification.text_color;
    let icon_style = Style::default().fg(text_color);
    let body_style = Style::default().fg(text_color);
    let max_width = centered_wrap_width(width, markdown::center_code_blocks(), 96);

    // Collapsed (or plain) content is always exactly one row: the preview is
    // truncated with an ellipsis so the badge stays the trailing token.
    let expanded = collapsible.is_some_and(|parsed| parsed.expanded);
    if title.starts_with("DM from ") && !expanded {
        let msg = DisplayMessage::swarm(title, content);
        return Some(vec![render_agent_dm_run(&[msg], width)]);
    }
    if !expanded {
        let preview = jcode_tui_messages::swarm_preview_line(&body, usize::MAX);
        let mut prefix = if notification.marker_before_icon {
            vec![Span::styled(
                format!("{}{}", notification.marker, icon),
                body_style,
            )]
        } else {
            let mut spans = vec![Span::styled(icon.clone(), icon_style)];
            if !notification.marker.is_empty() {
                spans.push(Span::styled(notification.marker.clone(), body_style));
            }
            spans
        };
        // Keep the full click target only when it fits. At very narrow widths
        // the preview wins rather than letting a badge force a second row.
        // Short plain notes stay clean: usage only appears on collapsible
        // messages or when the time since this agent's last message is known.
        let usage_text = (!notification.file_activity
            && (badge.is_some() || since_last_secs.is_some()))
        .then(|| swarm_notification_usage_label(content, since_last_secs))
        .flatten()
        .map(|usage| format!("  {usage}"))
        .filter(|usage| usage.width() + 8 < max_width);
        let usage_width = usage_text
            .as_deref()
            .map(UnicodeWidthStr::width)
            .unwrap_or(0);
        let badge_text = badge
            .map(|badge| format!("  {badge}"))
            .filter(|badge| badge.width() + usage_width < max_width);
        let badge_width = badge_text
            .as_deref()
            .map(UnicodeWidthStr::width)
            .unwrap_or(0);
        let completion_lane = collapsible
            .filter(|_| !notification.file_activity)
            .and_then(|parsed| {
                render_completion_lanes(parsed.body.trim(), max_width, text_color, true)
            })
            .and_then(|rows| rows.into_iter().next());
        if let Some(lane) = completion_lane {
            prefix.extend(lane.spans);
            if let Some((_, detail)) = preview.split_once(" · ") {
                prefix.push(Span::styled(format!(" · {detail}"), body_style));
            }
        } else {
            prefix.push(Span::styled(preview, body_style));
        }
        let mut line = super::truncate_line_with_ellipsis_to_width(
            &Line::from(prefix),
            max_width.saturating_sub(badge_width + usage_width).max(1),
        );
        if let Some(usage_text) = usage_text {
            line.spans
                .push(Span::styled(usage_text, Style::default().fg(dim_color())));
        }
        if let Some(badge_text) = badge_text {
            line.spans.push(Span::styled(
                badge_text,
                Style::default().fg(text_color).dim(),
            ));
        }
        for span in &mut line.spans {
            if span.style.fg.is_none() {
                span.style.fg = Some(text_color);
            }
        }
        let mut lines = vec![line];
        if markdown::center_code_blocks() {
            left_pad_lines_for_centered_mode(&mut lines, width);
        }
        return Some(lines);
    }

    let body_width = max_width.saturating_sub(3).max(1);
    let mut rendered_body = if body.is_empty() {
        vec![Line::from(Span::styled(String::new(), body_style))]
    } else if notification.file_activity {
        markdown::render_markdown_with_width(&body, Some(body_width))
    } else {
        render_completion_lane_body(&body, body_width, text_color).unwrap_or_else(|| {
            markdown::render_markdown_with_width_and_prose_color(
                &body,
                Some(body_width),
                text_color,
            )
        })
    };
    if rendered_body.is_empty() {
        rendered_body.push(Line::from(Span::styled(body, body_style)));
    }

    let mut lines = Vec::new();
    for (index, mut line) in rendered_body.into_iter().enumerate() {
        for span in &mut line.spans {
            if span.style.fg.is_none() {
                span.style.fg = Some(text_color);
            }
        }
        let mut spans = vec![if index == 0 && notification.marker_before_icon {
            Span::styled(format!("{}{}", notification.marker, icon), body_style)
        } else if index == 0 {
            Span::styled(icon.clone(), icon_style)
        } else {
            Span::raw("   ")
        }];
        if index == 0 && !notification.marker.is_empty() && !notification.marker_before_icon {
            spans.push(Span::styled(notification.marker.clone(), body_style));
        }
        spans.extend(line.spans);
        if index == 0
            && let Some(badge) = badge
        {
            let badge = Span::styled(format!("  {badge}"), Style::default().fg(text_color).dim());
            if notification.file_activity {
                // Wrap here with room for the badge. The later transcript wrap would split
                // "▾ hide" at its space, and the click target needs it whole.
                let wrap_width = body_width.saturating_sub(badge.width()).max(1);
                let mut rows = markdown::wrap_line(Line::from(spans), wrap_width);
                for row in rows.iter_mut().skip(1) {
                    row.spans.insert(0, Span::raw("   "));
                }
                if let Some(row) = rows.last_mut() {
                    row.spans.push(badge);
                }
                lines.extend(rows);
                continue;
            }
            spans.push(badge);
        }
        lines.push(Line::from(spans));
    }

    if markdown::center_code_blocks() {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    Some(lines)
}

/// "time since this agent's previous message, approx tokens" for a swarm
/// notification. Time is omitted when unknown (first message, replay).
fn swarm_notification_usage_label(content: &str, since_last_secs: Option<f32>) -> Option<String> {
    let tokens = swarm_notification_token_count(content);
    if tokens == 0 {
        return None;
    }
    let tokens = crate::util::format_approx_token_count(tokens);
    Some(
        match since_last_secs.filter(|secs| secs.is_finite() && *secs >= 0.0) {
            Some(secs) => format!(
                "{}, {tokens}",
                crate::message::Message::format_duration((secs as f64 * 1000.0).round() as u64)
            ),
            None => tokens,
        },
    )
}

pub(super) fn swarm_notification_token_count(content: &str) -> usize {
    let body = jcode_tui_messages::parse_collapsible_swarm_content(content)
        .map(|parsed| parsed.body)
        .unwrap_or(content);
    crate::util::estimate_tokens(body.trim())
}
