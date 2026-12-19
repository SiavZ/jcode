// Purpose: Build compact model, provider, account, context and branch lines shared by overview and runtime cards.
// Invariants: Reserve space for effort and clip to terminal cells. Prefer observed tokens and show stale context as updating.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── crates/jcode-tui/src/tui/session_facts.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// └── crates/jcode-tui/src/tui/info_widget_model.rs
use super::{AuthMethod, GitInfo, InfoWidgetData, text::clip};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

/// Model and effort, provider and auth, context bar, and branch.
pub(super) fn identity_lines(data: &InfoWidgetData, width: u16) -> Vec<Line<'static>> {
    let max = usize::from(width);
    let mut lines = Vec::new();
    if let Some(model) = data.model.as_deref().filter(|m| !m.trim().is_empty()) {
        // Size the model allowance from the real effort suffix so the row fits
        // its cells; the final pass ellipsizes if even the suffix cannot.
        let suffix = data
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map_or(String::new(), |effort| format!(" ({effort})"));
        let model_line = Line::from(Span::styled(
            crate::tui::session_facts::pretty_model(model),
            Style::default().fg(rgb(255, 150, 200)).bold(),
        ));
        let mut line = jcode_tui_render::truncate_line_with_ellipsis_to_width(
            &model_line,
            max.saturating_sub(UnicodeWidthStr::width(suffix.as_str())),
        );
        if !suffix.is_empty() {
            line.spans.push(Span::styled(
                suffix,
                Style::default().fg(rgb(255, 200, 100)),
            ));
        }
        lines.push(jcode_tui_render::truncate_line_with_ellipsis_to_width(
            &line, max,
        ));
    }

    let mut detail = Vec::new();
    if let Some(provider) = data
        .provider_name
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        detail.push(Span::styled(
            provider.to_lowercase(),
            Style::default().fg(rgb(140, 180, 255)),
        ));
    }
    if let Some(auth) = auth_label(data.auth_method) {
        if !detail.is_empty() {
            detail.push(Span::styled(" · ", Style::default().fg(rgb(80, 80, 90))));
        }
        detail.push(Span::styled(auth, Style::default().fg(rgb(140, 140, 150))));
    }
    if !detail.is_empty() {
        lines.push(Line::from(detail));
    }

    if let Some(account) = &data.window_account {
        lines.push(Line::from(Span::styled(
            format!("Account {}", account.display()),
            Style::default().fg(rgb(140, 140, 150)),
        )));
    }

    if let Some(line) = context_line(data, width) {
        lines.push(line);
    }

    if let Some(info) = data
        .git_info
        .as_ref()
        .filter(|g| !g.branch.trim().is_empty())
    {
        lines.push(branch_line(info, max));
    }
    lines
        .iter()
        .map(|line| jcode_tui_render::truncate_line_with_ellipsis_to_width(line, max))
        .collect()
}

fn auth_label(method: AuthMethod) -> Option<&'static str> {
    match method {
        AuthMethod::Unknown => None,
        AuthMethod::AnthropicOAuth
        | AuthMethod::OpenAIOAuth
        | AuthMethod::CopilotOAuth
        | AuthMethod::GeminiOAuth => Some("🔐 OAuth"),
        AuthMethod::ApiKey
        | AuthMethod::AnthropicApiKey
        | AuthMethod::OpenAIApiKey
        | AuthMethod::OpenRouterApiKey
        | AuthMethod::OpenCodeApiKey => Some("🔑 API Key"),
    }
}

/// `Context 236k/1000k ▰▰▱▱…`, or `None` before any context is known.
fn context_line(data: &InfoWidgetData, width: u16) -> Option<Line<'static>> {
    let label = if data.is_compacting {
        "Context📦"
    } else {
        "Context"
    };
    if data.context_info_stale {
        return Some(Line::from(vec![
            Span::styled(format!("{label} "), Style::default().fg(rgb(140, 140, 150))),
            Span::styled("updating...", Style::default().fg(rgb(220, 180, 80))),
        ]));
    }
    let used = match (data.observed_context_tokens, data.context_info.as_ref()) {
        (Some(tokens), _) => tokens as usize,
        (None, Some(info)) if info.total_chars > 0 => info.estimated_tokens(),
        _ => return None,
    };
    let limit = data
        .context_limit
        .unwrap_or(crate::provider::DEFAULT_CONTEXT_LIMIT)
        .max(1);
    let k = |t: usize| {
        if t >= 1000 {
            format!("{}k", t / 1000)
        } else {
            t.to_string()
        }
    };
    let tokens = format!("{}/{}", k(used), k(limit));
    let used_pct = ((used as f64 / limit as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let left_pct = 100u8.saturating_sub(used_pct);
    // Context usage renders through the shared limit bar, like every other
    // usage indicator: same glyphs, thresholds and used/left wording.
    let color = crate::tui::info_widget::usage_limit_color(left_pct);
    let mut spans = vec![
        Span::styled(format!("{label} "), Style::default().fg(rgb(140, 140, 150))),
        Span::styled(format!("{tokens} "), Style::default().fg(color).bold()),
    ];
    let percentage = format!(" {used_pct}% used").len();
    let fixed = UnicodeWidthStr::width(label) + 1 + tokens.len() + 1 + percentage;
    let cells = usize::from(width).saturating_sub(fixed).min(12);
    if cells >= 3 {
        spans.extend(crate::tui::info_widget::render_inline_limit_bar(
            left_pct,
            cells as u16,
            true,
        ));
    }
    Some(Line::from(spans))
}

/// Branch with ahead/behind and local change counts.
fn branch_line(info: &GitInfo, max: usize) -> Line<'static> {
    let mut spans = vec![
        Span::styled(" ", Style::default().fg(rgb(240, 160, 60))),
        Span::styled(
            clip(&info.branch, max.saturating_sub(24).max(6)),
            Style::default().fg(rgb(160, 160, 170)),
        ),
    ];
    for (count, sign, color) in [
        (info.ahead, "↑", rgb(100, 200, 100)),
        (info.behind, "↓", rgb(255, 140, 100)),
        (info.modified, "~", rgb(240, 200, 80)),
        (info.staged, "+", rgb(100, 200, 100)),
        (info.untracked, "?", rgb(140, 140, 150)),
    ] {
        if count > 0 {
            spans.push(Span::styled(
                format!(" {sign}{count}"),
                Style::default().fg(color),
            ));
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod dock_row_tests {
    use super::*;

    fn text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn effort_row_keeps_suffix_and_fits_the_narrowest_dock() {
        let data = InfoWidgetData {
            model: Some("claude-sonnet-very-long-model-name-for-the-dock".into()),
            reasoning_effort: Some("medium".into()),
            ..Default::default()
        };
        // Narrowest dock interior: 34 columns minus the two border cells.
        for width in [32u16, 20, 9, 4] {
            let lines = identity_lines(&data, width);
            let row = text(&lines[0]);
            assert!(
                UnicodeWidthStr::width(row.as_str()) <= usize::from(width),
                "{width}: {row:?}"
            );
            if width >= 20 {
                assert!(row.ends_with(" (medium)"), "{width}: {row:?}");
            }
        }
    }

    #[test]
    fn context_row_uses_the_shared_limit_bar() {
        let data = InfoWidgetData {
            observed_context_tokens: Some(60_000),
            context_limit: Some(100_000),
            ..Default::default()
        };
        let line = context_line(&data, 40).expect("context row");
        let shared = crate::tui::info_widget::render_inline_limit_bar(40, 12, true);
        assert!(
            line.spans.ends_with(&shared),
            "{:?} should end with the shared bar {:?}",
            line.spans,
            shared
        );
        assert!(UnicodeWidthStr::width(text(&line).as_str()) <= 40);
    }
}
