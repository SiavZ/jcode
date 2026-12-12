// Purpose: Keep ui messages helpers in bounded source units.


fn render_tool_failure_reason(content: &str, width: usize, indent: usize) -> Line<'static> {
    let clean = strip_ansi_escape_sequences(content);
    let summary = tools_ui::parse_tool_failure(&clean)
        .map(|failure| failure.reason)
        .unwrap_or_else(|| "Tool call failed".to_string());
    let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    super::truncate_line_with_ellipsis_to_width(
        &Line::from(Span::styled(
            format!("{}╰─{}", " ".repeat(indent), summary),
            Style::default().fg(dim_color()),
        )),
        width,
    )
}


fn token_badge_for_count(tokens: usize) -> ToolOutputTokenBadge {
    let color = match crate::util::approx_tool_output_token_severity(tokens) {
        crate::util::ApproxTokenSeverity::Normal => rgb(118, 118, 118),
        crate::util::ApproxTokenSeverity::Warning => rgb(214, 184, 92),
        crate::util::ApproxTokenSeverity::Danger => rgb(224, 118, 118),
    };
    ToolOutputTokenBadge {
        label: crate::util::format_approx_token_count(tokens),
        color,
    }
}

/// Extract the `Build: before → after` transition from a reload continuation
/// directive so the collapsed notice can still show the version change.
fn reload_build_transition(content: &str) -> Option<(&str, &str)> {
    let line = content
        .lines()
        .find_map(|line| line.trim().strip_prefix("Build: "))?;
    let (before, after) = line.split_once(" → ")?;
    let after = after
        .split(". ")
        .next()
        .unwrap_or(after)
        .trim()
        .trim_end_matches('.');
    let before = before.trim();
    (!before.is_empty() && !after.is_empty()).then_some((before, after))
}
