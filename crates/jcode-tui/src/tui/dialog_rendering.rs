// Purpose: Measure and paint the dialog body, rules and route-specific key guide in the assigned pane.
// Invariants: Skip undersized areas, truncate rows to the available cell width and show the tail of boxed output.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog_ask_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// └── crates/jcode-tui/src/tui/dialog_tests.rs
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

impl Dialog {
    /// Rows the dialog wants when drawn in the bottom pane: its full content
    /// plus the rule and the key guide.
    pub fn desired_height(&self, width: u16) -> u16 {
        let live = self.live_plugin_view();
        let Some(view) = live.as_ref().or_else(|| self.stack.last()) else {
            return 0;
        };
        let body = self.body_lines(
            view,
            usize::from(width.saturating_sub(4)).max(10),
            usize::MAX,
        );
        let chrome = if self.hint(view).is_some() { 3 } else { 1 };
        (body.len() + chrome).min(usize::from(u16::MAX)) as u16
    }

    /// Claude Code's key guides, per view. `/skills` has none: its hints
    /// are in the subtitle.
    fn hint(&self, view: &View) -> Option<String> {
        if matches!(view.route, Route::Plugin(_)) {
            return Some(
                "←/→ tabs · Type to search · ↑/↓ navigate · Enter select · Esc back".into(),
            );
        }
        if view.route == Route::PluginAddMarketplace {
            return Some("Type a marketplace source · Enter to add · Esc to cancel".into());
        }
        if view.route == Route::Skills {
            return None;
        }
        if view.route == Route::AskUser {
            return Some(self.ask_hint(view));
        }
        if view.on_escape.is_some() {
            return Some("Enter to confirm · Esc to cancel".to_string());
        }
        Some(
            match view.route {
                Route::McpList => "↑/↓ to navigate · Enter to confirm · Esc to cancel",
                Route::McpTool(..) => "Esc to go back",
                Route::Tasks if !view.items.is_empty() => {
                    "↑/↓ to navigate · Enter to view · x to stop · Esc to close"
                }
                Route::TaskShell(_) | Route::TaskProvider(_) => "x to stop · Esc to go back",
                Route::TaskAgent(_) => "Enter to open · m to message · x to stop · Esc back",
                _ if view.items.is_empty() => "Esc to go back",
                _ => "↑/↓ to navigate · Enter to select · Esc to back",
            }
            .to_string(),
        )
    }
}
