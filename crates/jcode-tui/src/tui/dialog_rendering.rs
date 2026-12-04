//! Purpose: render the shared dialog within its available terminal rows.
use super::*;

impl Dialog {
    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let live = self.live_plugin_view();
        let Some(view) = live.as_ref().or_else(|| self.stack.last()) else {
            return;
        };
        if area.height < 3 || area.width < 8 {
            return;
        }
        let rule = Line::from(Span::styled(
            "▔".repeat(usize::from(area.width)),
            Style::default().fg(accent_color()),
        ));
        let width = usize::from(area.width.saturating_sub(4)).max(10);
        // Rows never wrap: anything wider than the pane ends in an ellipsis.
        let fit = |line: Line<'static>| {
            jcode_tui_render::truncate_line_with_ellipsis_to_width(
                &indent(line, 3),
                usize::from(area.width),
            )
        };
        let hint = self.hint(view);
        // Rows left for the body once the rule and the guide are drawn.
        let chrome = if hint.is_some() { 3 } else { 1 };
        let budget = usize::from(area.height).saturating_sub(chrome);
        let mut lines = vec![rule];
        let body = self.body_lines(view, width, budget);
        let start = if view.boxed.is_some() {
            body.len().saturating_sub(budget)
        } else {
            0
        };
        lines.extend(body.into_iter().skip(start).take(budget).map(fit));
        if let Some(hint) = hint {
            lines.push(Line::from(""));
            lines.push(fit(Line::from(Span::styled(
                hint,
                Style::default()
                    .fg(dim_color())
                    .add_modifier(Modifier::ITALIC),
            ))));
        }
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(lines), area);
    }
}
