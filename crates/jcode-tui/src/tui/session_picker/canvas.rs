// Purpose: Position the compact search card over the transcript and paint the Claude takeover prompt above the picker.
// Invariants: Clamp card bounds to the terminal, reserve the list region and draw confirmation last.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// └── crates/jcode-tui/src/tui/session_picker/frame.rs
//! Full conversation canvas with a bounded, positive-space resume control card.
use super::*;

pub(super) fn panel_area(area: Rect) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    let width = ((area.width as u32 * 36 / 100) as u16)
        .clamp(30, 52)
        .min(area.width.saturating_sub(12).max(1));
    // Leave room for the shared product/session header, but never follow the
    // selected transcript's variable prompt and todo bands. This is a control
    // overlay: its position and size must stay put while browsing sessions.
    let min_top = 5.min(area.height.saturating_sub(4));
    let available = area.height.saturating_sub(min_top).saturating_sub(2).max(1);
    let height = ((area.height as u32 * 4 / 5) as u16).max(6).min(available);
    let top = ((area.height - height) / 2).max(min_top);
    Rect::new(
        area.right()
            .saturating_sub(width + area.width.saturating_sub(width).min(2)),
        area.y + top,
        width,
        height,
    )
}

impl SessionPicker {
    pub(super) fn render_resume_canvas(&mut self, frame: &mut Frame) {
        let area = frame.area();
        frame.render_widget(Clear, area);
        self.poll_preview_load();
        self.ensure_selected_preview_loading();
        let panel = panel_area(area);
        self.reserved_panel_area = Some(panel);
        self.last_preview_area = Some(area);
        self.render_preview(frame, area);

        // Search and session selection share one bounded overlay card. Painting
        // it last leaves the underlying session's wrapping and scroll unchanged.
        frame.render_widget(Clear, panel);
        let banner_rows = u16::from(self.crashed_sessions.is_some() && panel.height > 5);
        if banner_rows > 0 {
            self.render_crash_banner(frame, Rect { height: 1, ..panel });
        }
        let search = Rect {
            y: panel.y + banner_rows,
            height: u16::from(panel.height > banner_rows),
            ..panel
        };
        let query = if self.search_query.is_empty() && !self.search_active {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(rgb(186, 139, 255))),
                Span::styled("Search sessions", Style::default().fg(rgb(130, 130, 145))),
            ])
        } else {
            Line::from(vec![
                Span::styled(" 🔍 ", Style::default().fg(rgb(186, 139, 255))),
                Span::styled(
                    self.search_query.clone(),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    if self.search_active { "▎" } else { "" },
                    Style::default().fg(rgb(186, 139, 255)),
                ),
            ])
        };
        let query =
            jcode_tui_render::truncate_line_with_ellipsis_to_width(&query, search.width as usize);
        frame.render_widget(
            Paragraph::new(query).style(Style::default().bg(rgb(25, 25, 30))),
            search,
        );
        let controls_height = banner_rows + search.height;
        let list = Rect {
            y: panel.y + controls_height,
            height: panel.height.saturating_sub(controls_height),
            ..panel
        };
        self.last_list_area = Some(list);
        self.render_session_list(frame, list);
        self.render_claude_takeover_confirmation(frame);
    }
}

impl SessionPicker {
    pub(super) fn render_claude_takeover_confirmation(&self, frame: &mut Frame) {
        let Some(target) = self.pending_claude_takeover.as_ref() else {
            return;
        };
        let ResumeTarget::ClaudeCodeSession { session_id, .. } = target else {
            return;
        };
        let frame_area = frame.area();
        if frame_area.width < 8 || frame_area.height < 5 {
            return;
        }
        let width = frame_area.width.saturating_sub(4).min(74);
        let height = frame_area.height.saturating_sub(2).min(8);
        let area = Rect {
            x: frame_area.x + frame_area.width.saturating_sub(width) / 2,
            y: frame_area.y + frame_area.height.saturating_sub(height) / 2,
            width,
            height,
        };
        frame.render_widget(Clear, area);
        let body = vec![
            Line::from(Span::styled(
                format!(
                    "Take over live Claude session {}?",
                    jcode_core::util::truncate_str(session_id, 12)
                ),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Jcode will prepare the transcript first, then ask Claude to exit.",
                Style::default().fg(rgb(190, 190, 200)),
            )),
            Line::from(Span::styled(
                "Enter/Y confirm · Esc/N cancel",
                Style::default()
                    .fg(rgb(255, 193, 7))
                    .add_modifier(Modifier::BOLD),
            )),
        ];
        let modal = Paragraph::new(body)
            .block(
                Block::default()
                    .title(" Explicit Claude takeover ")
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(rgb(255, 193, 7))),
            )
            .wrap(ratatui::widgets::Wrap { trim: false });
        frame.render_widget(modal, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_card_uses_eighty_percent_height_without_a_row_cap() {
        for height in [40, 50, 80, 100, 160] {
            let area = Rect::new(3, 7, 120, height);
            let panel = panel_area(area);
            assert_eq!(panel.height, height * 4 / 5);
            assert_eq!(panel.y - area.y, ((height - panel.height) / 2).max(5));
            assert!(panel.x > area.x + area.width / 2);
        }
    }

    #[test]
    fn resume_card_stays_within_small_terminal_bounds() {
        for width in 0..65 {
            for height in 0..50 {
                let area = Rect::new(3, 7, width, height);
                let panel = panel_area(area);
                assert!(panel.x >= area.x && panel.right() <= area.right());
                assert!(panel.y >= area.y && panel.bottom() <= area.bottom());
                if width > 0 && height >= 9 {
                    assert!(panel.y >= area.y + 5);
                    assert!(panel.bottom() <= area.bottom() - 2);
                }
            }
        }
    }
}
