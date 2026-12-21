// Purpose: Keep ui messages helpers in bounded source units.


fn compact_failure_line(summary: &str, width: usize, indent: usize) -> Line<'static> {
    // Normalize only the preview. Strip controls before matching credentials
    // and redact before clipping so neither half of a token can leak.
    let mut summary = strip_ansi_escape_sequences(summary);
    summary.retain(|ch| {
        (ch.is_whitespace() || !ch.is_control())
            && !matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    });
    let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    let summary = crate::message::redact_preview_secrets(&summary);
    // Preserve the cause after long paths, not just the directory prefix.
    let summary =
        jcode_tui_tool_display::truncate_middle_display(&summary, width.saturating_sub(indent + 2));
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
