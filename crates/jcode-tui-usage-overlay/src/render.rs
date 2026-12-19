// Purpose: Render the centered usage panel, summary counters, filtered item list and selected details.
// Invariants: Derive visible rows from the selection and available list height and allow detail text to wrap.
// Outbound module/file tree:
// crates/jcode-tui-usage-overlay/src/render.rs
// ├── crates/jcode-tui-usage-overlay/src/lib.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-usage-overlay/src/render.rs
// └── crates/jcode-tui-usage-overlay/src/lib.rs
use super::*;
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Paragraph, Wrap},
};

const PANEL_BG: Color = Color::Rgb(24, 28, 40);
const PANEL_BORDER: Color = Color::Rgb(90, 95, 110);
const PANEL_BORDER_ACTIVE: Color = Color::Rgb(120, 140, 190);
const SECTION_BORDER: Color = Color::Rgb(70, 78, 94);
const SELECTED_BG: Color = Color::Rgb(38, 42, 56);
const MUTED: Color = Color::Rgb(140, 146, 163);
const MUTED_DARK: Color = Color::Rgb(100, 106, 122);
const OVERLAY_PERCENT_X: u16 = 88;
const OVERLAY_PERCENT_Y: u16 = 74;

impl UsageOverlay {
    pub fn render(&self, frame: &mut Frame) {
        let area = centered_rect(OVERLAY_PERCENT_X, OVERLAY_PERCENT_Y, frame.area());

        let block = Block::default()
            .title(format!(" {} ", self.title))
            .title_bottom(Line::from(vec![
                hotkey(" Up/Down "),
                Span::styled(" navigate  ", Style::default().fg(MUTED_DARK)),
                hotkey(" type "),
                Span::styled(" filter  ", Style::default().fg(MUTED_DARK)),
                hotkey(" /usage "),
                Span::styled(" refresh  ", Style::default().fg(MUTED_DARK)),
                hotkey(" Esc "),
                Span::styled(" clear / close ", Style::default().fg(MUTED_DARK)),
            ]))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(PANEL_BORDER));
        frame.render_widget(block, area);

        let inner = Rect {
            x: area.x + 1,
            y: area.y + 1,
            width: area.width.saturating_sub(2),
            height: area.height.saturating_sub(2),
        };
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(5),
                Constraint::Min(10),
                Constraint::Length(2),
            ])
            .split(inner);

        self.render_header(frame, rows[0]);

        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(39), Constraint::Percentage(61)])
            .split(rows[1]);

        self.render_item_list(frame, body[0]);
        self.render_detail_pane(frame, body[1]);

        let footer = Paragraph::new(Line::from(vec![
            Span::styled("Focus ", Style::default().fg(MUTED_DARK)),
            Span::styled(
                "Use this panel to compare provider headroom and reset times without cluttering the chat transcript.",
                Style::default().fg(MUTED),
            ),
        ]));
        frame.render_widget(footer, rows[2]);
    }

    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let block = Block::default()
            .title(Span::styled(
                " Usage overview ",
                Style::default().fg(Color::White).bold(),
            ))
            .borders(Borders::ALL)
            .style(Style::default().bg(PANEL_BG))
            .border_style(Style::default().fg(SECTION_BORDER));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let lines = vec![
            Line::from(vec![
                Span::styled("Filter ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    if self.filter.is_empty() {
                        "type provider or plan name".to_string()
                    } else {
                        self.filter.clone()
                    },
                    if self.filter.is_empty() {
                        Style::default().fg(Color::Gray).italic()
                    } else {
                        Style::default().fg(Color::White)
                    },
                ),
                Span::styled(
                    format!("  ·  {} results", self.filtered.len()),
                    Style::default().fg(MUTED_DARK),
                ),
            ]),
            Line::from(vec![
                metric_span(
                    "providers",
                    self.summary.provider_count,
                    Color::Rgb(111, 214, 181),
                ),
                Span::raw("  "),
                metric_span(
                    "watch",
                    self.summary.warning_count,
                    Color::Rgb(255, 196, 112),
                ),
                Span::raw("  "),
                metric_span(
                    "high",
                    self.summary.critical_count,
                    Color::Rgb(255, 146, 110),
                ),
                Span::raw("  "),
                metric_span(
                    "errors",
                    self.summary.error_count,
                    Color::Rgb(232, 134, 134),
                ),
                if self.summary.session_visible {
                    Span::styled("  · session included", Style::default().fg(MUTED_DARK))
                } else {
                    Span::raw("")
                },
            ]),
        ];

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn render_item_list(&self, frame: &mut Frame, area: Rect) {
        let title = if self.filtered.is_empty() {
            " Sources ".to_string()
        } else {
            format!(" Sources ({}/{}) ", self.selected + 1, self.filtered.len())
        };
        let block = Block::default()
            .title(Span::styled(
                title,
                Style::default().fg(Color::White).bold(),
            ))
            .borders(Borders::ALL)
            .style(Style::default().bg(PANEL_BG))
            .border_style(Style::default().fg(PANEL_BORDER_ACTIVE));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        if self.filtered.is_empty() {
            frame.render_widget(
                Paragraph::new("No usage items match the current filter.")
                    .style(Style::default().fg(MUTED))
                    .wrap(Wrap { trim: false }),
                inner,
            );
            return;
        }

        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut selected_line = 0usize;
        for (visible_idx, item_idx) in self.filtered.iter().enumerate() {
            let item = &self.items[*item_idx];
            let selected = visible_idx == self.selected;
            if selected {
                selected_line = lines.len();
            }
            let title_style = if selected {
                Style::default().fg(Color::White).bg(SELECTED_BG).bold()
            } else {
                Style::default().fg(Color::White)
            };
            let subtitle_style = if selected {
                Style::default().fg(MUTED).bg(SELECTED_BG)
            } else {
                Style::default().fg(MUTED)
            };
            let badge_style = Style::default()
                .fg(item.status.color())
                .bg(if selected { SELECTED_BG } else { PANEL_BG })
                .bold();
            let marker = if selected { "›" } else { " " };
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{} {} ", marker, item.status.icon()),
                    Style::default().fg(item.status.color()).bg(if selected {
                        SELECTED_BG
                    } else {
                        PANEL_BG
                    }),
                ),
                Span::styled(
                    truncate_with_ellipsis(&item.title, inner.width.saturating_sub(16) as usize),
                    title_style,
                ),
                Span::raw(" "),
                Span::styled(format!("[{}]", item.status.label()), badge_style),
            ]));
            lines.push(Line::from(Span::styled(
                format!("   {}", item.subtitle),
                subtitle_style,
            )));
            lines.push(Line::from(""));
        }

        let visible_height = inner.height.max(1) as usize;
        let scroll = selected_line.saturating_sub(visible_height.saturating_sub(3));
        frame.render_widget(
            Paragraph::new(lines)
                .scroll((scroll.min(u16::MAX as usize) as u16, 0))
                .wrap(Wrap { trim: false }),
            inner,
        );
    }

    fn render_detail_pane(&self, frame: &mut Frame, area: Rect) {
        let selected = self.selected_item();
        let title = selected
            .map(|item| format!(" {} · {} ", item.title, item.status.label()))
            .unwrap_or_else(|| " Usage details ".to_string());
        let border_color = selected
            .map(|item| item.status.color())
            .unwrap_or(PANEL_BORDER_ACTIVE);
        let block = Block::default()
            .title(Span::styled(
                title,
                Style::default().fg(Color::White).bold(),
            ))
            .borders(Borders::ALL)
            .style(Style::default().bg(PANEL_BG))
            .border_style(Style::default().fg(border_color));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let lines: Vec<Line<'static>> = match selected {
            Some(item) => item
                .detail_lines
                .iter()
                .map(|line| {
                    if line.is_empty() {
                        Line::from("")
                    } else if let Some(rest) = line.strip_prefix("## ") {
                        Line::from(Span::styled(
                            format!("  {}", rest),
                            Style::default().fg(Color::White).bold(),
                        ))
                    } else if let Some(rest) = line.strip_prefix("• ") {
                        Line::from(vec![
                            Span::styled("  • ", Style::default().fg(MUTED_DARK)),
                            Span::styled(rest.to_string(), Style::default().fg(MUTED)),
                        ])
                    } else {
                        Line::from(Span::styled(line.clone(), Style::default().fg(MUTED)))
                    }
                })
                .collect(),
            None => vec![Line::from(Span::styled(
                "No usage item selected.",
                Style::default().fg(MUTED),
            ))],
        };

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }
}

fn hotkey(text: &'static str) -> Span<'static> {
    Span::styled(text, Style::default().fg(Color::White).bg(Color::DarkGray))
}

fn metric_span(label: &'static str, value: usize, color: Color) -> Span<'static> {
    Span::styled(
        format!("{} {}", label, value),
        Style::default().fg(color).bold(),
    )
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup[1])[1]
}
