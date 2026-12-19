// Purpose: Paint the provider header, visible list and selected authentication details.
// Invariants: Keep the overlay centered and record the list geometry used to interpret mouse input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/login_picker/render.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/login_picker/render.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// └── crates/jcode-tui/src/tui/login_picker/tests.rs
use super::*;

impl LoginPicker {
    pub fn render(&mut self, frame: &mut Frame) {
        let area = centered_rect(OVERLAY_PERCENT_X, OVERLAY_PERCENT_Y, frame.area());

        let block = Block::default()
            .title(format!(" {} ", self.title))
            .title_bottom(Line::from(vec![
                hotkey(" Enter "),
                Span::styled(" login  ", Style::default().fg(MUTED_DARK)),
                hotkey(" Up/Down "),
                Span::styled(" navigate  ", Style::default().fg(MUTED_DARK)),
                hotkey(" Click "),
                Span::styled(" select  ", Style::default().fg(MUTED_DARK)),
                hotkey(" type "),
                Span::styled(" filter  ", Style::default().fg(MUTED_DARK)),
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
                Constraint::Length(3),
                Constraint::Min(12),
                Constraint::Length(2),
            ])
            .split(inner);

        self.render_header(frame, rows[0]);

        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(37), Constraint::Percentage(63)])
            .split(rows[1]);

        self.render_provider_list(frame, body[0]);
        self.render_detail_pane(frame, body[1]);

        let footer = Paragraph::new(Line::from(vec![
            Span::styled("Tip ", Style::default().fg(MUTED_DARK)),
            Span::styled(
                "Move or click through providers on the left; the focused provider expands on the right with setup and account details.",
                Style::default().fg(MUTED),
            ),
        ]));
        frame.render_widget(footer, rows[2]);
    }

    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let block = Block::default()
            .title(Span::styled(
                " Login overview ",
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
                        "type provider, status, or auth method".to_string()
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
                    "configured",
                    self.summary.ready_count,
                    Color::Rgb(111, 214, 181),
                ),
                Span::raw("  "),
                metric_span(
                    "attention",
                    self.summary.attention_count,
                    Color::Rgb(255, 196, 112),
                ),
                Span::raw("  "),
                metric_span("setup", self.summary.setup_count, Color::Rgb(160, 168, 188)),
                Span::raw("  "),
                metric_span(
                    "recommended",
                    self.summary.recommended_count,
                    Color::Rgb(196, 170, 255),
                ),
            ]),
        ];

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn render_provider_list(&mut self, frame: &mut Frame, area: Rect) {
        let title = if self.filtered.is_empty() {
            " Providers ".to_string()
        } else {
            format!(
                " Providers ({}/{}) ",
                self.selected + 1,
                self.filtered.len()
            )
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
        self.last_provider_list_area = Some(inner);

        let available_items = inner.height.max(1) as usize;
        let start = self.visible_window_start(available_items);
        let end = (start + available_items).min(self.filtered.len());

        let mut lines = Vec::new();
        if self.filtered.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matching providers.",
                Style::default().fg(Color::Gray).italic(),
            )));
            lines.push(Line::from(Span::styled(
                "Try `openai`, `oauth`, `configured`, or `setup`.",
                Style::default().fg(MUTED),
            )));
        } else {
            for visible_idx in start..end {
                let idx = self.filtered[visible_idx];
                let item = &self.items[idx];
                let selected = visible_idx == self.selected;
                let row_style = if selected {
                    Style::default().bg(SELECTED_BG)
                } else {
                    Style::default()
                };

                let row_width = inner.width.saturating_sub(2) as usize;
                let name =
                    truncate_with_ellipsis(item.provider.display_name, row_width.saturating_sub(2));
                let visible_name_len = name.chars().count();
                let padding = row_width.saturating_sub(visible_name_len + 2);

                lines.push(Line::from(vec![
                    Span::styled(
                        if selected { "› " } else { "  " },
                        row_style.fg(Color::White),
                    ),
                    Span::styled(name, row_style.patch(provider_style(item.provider.id))),
                    Span::styled(" ".repeat(padding), row_style),
                    Span::styled(item.status_icon(), row_style.fg(item.status_color()).bold()),
                ]));
            }
        }

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn render_detail_pane(&self, frame: &mut Frame, area: Rect) {
        let title = self
            .selected_item()
            .map(|item| format!(" {} ", item.provider.display_name))
            .unwrap_or_else(|| " Details ".to_string());
        let block = Block::default()
            .title(Span::styled(
                title,
                Style::default().fg(Color::White).bold(),
            ))
            .borders(Borders::ALL)
            .style(Style::default().bg(PANEL_BG))
            .border_style(Style::default().fg(SECTION_BORDER));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let Some(item) = self.selected_item() else {
            frame.render_widget(
                Paragraph::new("No provider selected").style(Style::default().fg(Color::DarkGray)),
                inner,
            );
            return;
        };

        let aliases = if item.provider.aliases.is_empty() {
            "none".to_string()
        } else {
            item.provider.aliases.join(", ")
        };
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    item.status_icon(),
                    Style::default().fg(item.status_color()).bold(),
                ),
                Span::styled(
                    format!(" {}", item.status_label()),
                    Style::default().fg(item.status_color()).bold(),
                ),
            ]),
            Line::from(vec![
                Span::styled("Provider ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    item.provider.display_name.to_string(),
                    provider_style(item.provider.id),
                ),
                if item.provider.recommended {
                    Span::styled(
                        "  recommended",
                        Style::default().fg(Color::Rgb(196, 170, 255)),
                    )
                } else {
                    Span::raw("")
                },
            ]),
            Line::from(vec![
                Span::styled("Login command ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    format!("/login {}", item.provider.id),
                    Style::default().fg(Color::White),
                ),
            ]),
            Line::from(vec![Span::styled(
                "Authentication",
                Style::default().fg(MUTED_DARK).bold(),
            )]),
            Line::from(vec![Span::styled(
                item.provider.auth_kind.label(),
                Style::default()
                    .fg(auth_kind_color(item.provider.auth_kind.label()))
                    .bold(),
            )]),
            Line::from(""),
            Line::from(vec![Span::styled(
                "Detected setup",
                Style::default().fg(MUTED_DARK).bold(),
            )]),
            Line::from(vec![Span::styled(
                item.method_detail.clone(),
                Style::default().fg(MUTED),
            )]),
            Line::from(""),
            Line::from(vec![Span::styled(
                "What you need",
                Style::default().fg(MUTED_DARK).bold(),
            )]),
            Line::from(vec![Span::styled(
                item.provider.menu_detail.to_string(),
                Style::default().fg(Color::White),
            )]),
            Line::from(""),
            Line::from(vec![
                Span::styled("Aliases ", Style::default().fg(MUTED_DARK)),
                Span::styled(aliases, Style::default().fg(MUTED)),
            ]),
            Line::from(vec![
                Span::styled("Numbered accounts ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    if provider_supports_named_accounts(item.provider) {
                        "supported"
                    } else {
                        "not used for this provider"
                    },
                    Style::default().fg(MUTED),
                ),
            ]),
        ];

        let account_lines = account_detail_lines(item.provider);
        if !account_lines.is_empty() {
            lines.push(Line::from(""));
            lines.extend(account_lines);
        }

        lines.push(Line::from(""));
        lines.push(Line::from(vec![Span::styled(
            "Press Enter to begin login.",
            Style::default().fg(Color::Rgb(170, 210, 255)),
        )]));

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

fn provider_style(provider_id: &str) -> Style {
    let color = match provider_id {
        "claude" => Color::Rgb(229, 187, 111),
        "openai" => Color::Rgb(111, 214, 181),
        "gemini" | "google" => Color::Rgb(129, 184, 255),
        "copilot" => Color::Rgb(182, 154, 255),
        "cursor" => Color::Rgb(131, 215, 255),
        "openrouter"
        | "openai-compatible"
        | "opencode"
        | "opencode-go"
        | "zai"
        | "chutes"
        | "cerebras"
        | "alibaba-coding-plan"
        | "antigravity"
        | "jcode" => Color::Rgb(189, 200, 255),
        _ => Color::Rgb(180, 190, 220),
    };
    Style::default().fg(color).bold()
}

fn auth_kind_color(kind: &str) -> Color {
    match kind {
        "OAuth" => Color::Rgb(129, 184, 255),
        "API key" => Color::Rgb(182, 154, 255),
        "device code" => Color::Rgb(111, 214, 181),
        "CLI" => Color::Rgb(131, 215, 255),
        "API key / CLI" => Color::Rgb(229, 187, 111),
        "local endpoint" => Color::Rgb(111, 214, 181),
        _ => Color::Rgb(180, 190, 220),
    }
}

fn truncate_with_ellipsis(input: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= width {
        return input.to_string();
    }
    if width <= 3 {
        return ".".repeat(width);
    }
    let mut out: String = chars.into_iter().take(width - 3).collect();
    out.push_str("...");
    out
}

pub(super) fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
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
