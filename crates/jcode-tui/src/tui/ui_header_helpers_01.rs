// Purpose: Keep ui header helpers in bounded source units.
fn updates_box_lines_from_entries(
    w: usize,
    max_lines: usize,
    new_entries: &[String],
) -> Vec<Line<'static>> {
    if new_entries.is_empty() {
        return Vec::new();
    }

    // Budget for content lines inside the box (borders take 2 lines).
    let content_budget = (max_lines - 2).min(8);
    let has_more = new_entries.len() > content_budget;
    let display_count = if has_more {
        content_budget.saturating_sub(1)
    } else {
        new_entries.len()
    };

    let mut content: Vec<Line> = Vec::new();
    for entry in new_entries.iter().take(display_count) {
        content.push(Line::from(Span::styled(
            format!("• {}", entry),
            Style::default().fg(dim_color()),
        )));
    }
    if has_more {
        content.push(Line::from(Span::styled(
            format!(
                "  …{} more · /changelog to see all",
                new_entries.len() - display_count
            ),
            Style::default().fg(dim_color()),
        )));
    }
    if content.is_empty() {
        return Vec::new();
    }

    render_rounded_box(
        "Updates",
        content,
        w.saturating_sub(2),
        Style::default().fg(dim_color()),
    )
    .into_iter()
    .map(|line| line.alignment(Alignment::Left))
    .collect()
}


/// Build both header sections from one authentication snapshot. Credential
/// discovery can touch several files on Windows, so the render path must not
/// repeat it for the persistent and secondary portions of the same frame.
pub(in crate::tui) fn build_header_sections(
    app: &dyn TuiState,
    width: u16,
) -> (Vec<Line<'static>>, Vec<Line<'static>>) {
    // Only dashboard snapshots have startup facts. Never consult the viewer's
    // credentials, local tools, version or environment to fill missing fields.
    if app.is_replay() {
        return match app.replay_snapshot() {
            Some(facts) if !facts.background => replay::sections(app, facts, width),
            _ => Default::default(),
        };
    }
    let start = std::time::Instant::now();
    let auth = app.auth_status();
    let auth_ms = start.elapsed().as_millis();
    let active = ActiveCredentialOverrides::from_app(app);
    let active_ms = start.elapsed().as_millis() - auth_ms;
    let persistent = fit_header_lines(
        build_persistent_header_with_auth(app, width, &auth, active),
        width,
    );
    let persistent_ms = start.elapsed().as_millis() - auth_ms - active_ms;
    let secondary = fit_header_lines(
        build_header_lines_with_auth(app, width, &auth, active),
        width,
    );
    let total_ms = start.elapsed().as_millis();
    if total_ms >= 20 {
        crate::logging::info(&format!(
            "[TIMING] header_sections: total={total_ms}ms auth={auth_ms}ms active={active_ms}ms persistent={persistent_ms}ms secondary={}ms",
            total_ms - auth_ms - active_ms - persistent_ms
        ));
    }
    (persistent, secondary)
}
