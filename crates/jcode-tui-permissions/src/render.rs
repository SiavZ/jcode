// Purpose: Render pending requests, urgency, rationale, denial input, save errors and completion totals.
// Invariants: Keep the selection in view and display failed saves without removing the pending request.
// Outbound module/file tree:
// crates/jcode-tui-permissions/src/render.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── external: chrono [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-permissions/src/render.rs
// ├── crates/jcode-tui-permissions/src/driver.rs
// └── crates/jcode-tui-permissions/src/lib.rs
use super::*;
use jcode_tui_style::rgb;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
};

impl PermissionsApp {
    pub(super) fn render(&self, frame: &mut Frame) {
        let area = frame.area();

        if self.done {
            self.render_done(frame, area);
            return;
        }

        if self.requests.is_empty() {
            self.render_empty(frame, area);
            return;
        }

        let outer = Block::default()
            .title(format!(" Permissions ({} pending) ", self.requests.len()))
            .title_style(
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(rgb(80, 80, 90)));
        let inner = outer.inner(area);
        frame.render_widget(outer, area);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(5),
                Constraint::Length(1),
                Constraint::Length(detail_height(inner.height)),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(inner);

        self.render_list(frame, chunks[0]);
        self.render_separator(frame, chunks[1]);
        self.render_detail(frame, chunks[2]);
        if let Some(error) = &self.save_error {
            let area = chunks[3];
            let line = Line::styled(error.as_str(), Style::default().fg(rgb(255, 100, 100)));
            if !area.is_empty() && line.width() > usize::from(area.width) {
                let buf = frame.buffer_mut();
                let (x, y) = buf.set_line(area.x, area.y, &line, area.width - 1);
                buf.set_string(x, y, "…", line.style);
            } else {
                frame.render_widget(line, area);
            }
        } else {
            self.render_separator(frame, chunks[3]);
        }
        self.render_help(frame, chunks[4]);
    }

    fn render_list(&self, frame: &mut Frame, area: Rect) {
        let now = Utc::now();
        let mut lines: Vec<Line> = Vec::new();

        for (i, req) in self.requests.iter().enumerate() {
            let is_selected = i == self.selected;
            let cursor = if is_selected { "❯" } else { " " };

            let (urgency_icon, urgency_color) = match req.urgency {
                Urgency::High => ("●", rgb(255, 100, 100)),
                Urgency::Normal => ("●", rgb(255, 200, 100)),
                Urgency::Low => ("○", rgb(120, 120, 130)),
            };

            let age = format_age(now - req.created_at);

            let action_style = if is_selected {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(rgb(180, 180, 190))
            };

            let desc_style = if is_selected {
                Style::default().fg(rgb(160, 160, 170))
            } else {
                Style::default().fg(rgb(120, 120, 130))
            };

            let urgency_label = match req.urgency {
                Urgency::High => "high",
                Urgency::Normal => "normal",
                Urgency::Low => "low",
            };

            let action_text = format!(" [{}] {}", urgency_label, req.action);

            let remaining = area
                .width
                .saturating_sub(action_text.len() as u16 + age.len() as u16 + 6);
            let padding = " ".repeat(remaining as usize);

            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", cursor),
                    Style::default().fg(if is_selected {
                        rgb(140, 180, 255)
                    } else {
                        rgb(60, 60, 70)
                    }),
                ),
                Span::styled(
                    format!("{} ", urgency_icon),
                    Style::default().fg(urgency_color),
                ),
                Span::styled(action_text, action_style),
                Span::raw(padding),
                Span::styled(format!("{} ", age), Style::default().fg(rgb(100, 100, 110))),
            ]));

            let desc_text = truncate(&req.description, area.width.saturating_sub(8) as usize);
            lines.push(Line::from(vec![
                Span::raw("      "),
                Span::styled(desc_text, desc_style),
            ]));

            if i < self.requests.len() - 1 {
                lines.push(Line::raw(""));
            }
        }

        let visible_height = area.height as usize;
        let lines_per_item = 3;
        let selected_start = self.selected * lines_per_item;
        let scroll = if selected_start + lines_per_item > visible_height {
            (selected_start + lines_per_item).saturating_sub(visible_height)
        } else {
            0
        };

        let para = Paragraph::new(lines).scroll((scroll as u16, 0));
        frame.render_widget(para, area);
    }

    fn render_separator(&self, frame: &mut Frame, area: Rect) {
        let sep = "─".repeat(area.width as usize);
        let line = Line::from(Span::styled(sep, Style::default().fg(rgb(60, 60, 70))));
        frame.render_widget(Paragraph::new(vec![line]), area);
    }

    fn render_detail(&self, frame: &mut Frame, area: Rect) {
        let Some(req) = self.selected_request() else {
            return;
        };

        let mut lines: Vec<Line<'static>> = Vec::new();

        let label_style = Style::default()
            .fg(rgb(140, 180, 255))
            .add_modifier(Modifier::BOLD);
        let value_style = Style::default().fg(rgb(180, 180, 190));
        let review = extract_permission_review(req);

        push_wrapped_field(
            &mut lines,
            " Summary: ",
            &review.summary,
            area.width,
            label_style,
            value_style,
        );
        push_wrapped_field(
            &mut lines,
            " Why: ",
            &review.why_permission_needed,
            area.width,
            label_style,
            value_style,
        );

        if let Some(current_activity) = review.current_activity.as_deref() {
            push_wrapped_field(
                &mut lines,
                " Activity: ",
                current_activity,
                area.width,
                label_style,
                value_style,
            );
        }

        if !review.planned_steps.is_empty() {
            let plan = summarize_list(&review.planned_steps, " -> ", 4);
            push_wrapped_field(
                &mut lines,
                " Plan: ",
                &plan,
                area.width,
                label_style,
                value_style,
            );
        }

        if !review.files.is_empty() {
            let files = summarize_list(&review.files, ", ", 6);
            push_wrapped_field(
                &mut lines,
                " Files: ",
                &files,
                area.width,
                label_style,
                value_style,
            );
        }

        if !review.commands.is_empty() {
            let commands = summarize_list(&review.commands, " ; ", 4);
            push_wrapped_field(
                &mut lines,
                " Commands: ",
                &commands,
                area.width,
                label_style,
                value_style,
            );
        }

        if let Some(expected_outcome) = review.expected_outcome.as_deref() {
            push_wrapped_field(
                &mut lines,
                " Outcome: ",
                expected_outcome,
                area.width,
                label_style,
                value_style,
            );
        }

        if let Some(impact) = review.impact.as_deref() {
            push_wrapped_field(
                &mut lines,
                " Impact: ",
                impact,
                area.width,
                label_style,
                value_style,
            );
        }

        if !review.risks.is_empty() {
            let risks = summarize_list(&review.risks, " | ", 4);
            push_wrapped_field(
                &mut lines,
                " Risks: ",
                &risks,
                area.width,
                label_style,
                value_style,
            );
        }

        if let Some(rollback_plan) = review.rollback_plan.as_deref() {
            push_wrapped_field(
                &mut lines,
                " Rollback: ",
                rollback_plan,
                area.width,
                label_style,
                value_style,
            );
        }

        lines.push(Line::raw(""));

        lines.push(Line::from(vec![
            Span::styled(" ID: ", label_style),
            Span::styled(req.id.clone(), Style::default().fg(rgb(100, 100, 110))),
        ]));

        lines.push(Line::from(vec![
            Span::styled(" Created: ", label_style),
            Span::styled(
                req.created_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                Style::default().fg(rgb(100, 100, 110)),
            ),
        ]));

        if req.wait {
            lines.push(Line::from(vec![
                Span::styled(" ⏳ ", Style::default().fg(rgb(255, 200, 100))),
                Span::styled(
                    "Agent is waiting for this decision",
                    Style::default().fg(rgb(255, 200, 100)),
                ),
            ]));
        }

        if let Some(ref deny_text) = self.deny_input {
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                Span::styled(
                    " Deny reason: ",
                    Style::default()
                        .fg(rgb(255, 100, 100))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{}▌", deny_text), Style::default().fg(Color::White)),
            ]));
        }

        let para = Paragraph::new(lines).wrap(Wrap { trim: false });
        frame.render_widget(para, area);
    }

    fn render_help(&self, frame: &mut Frame, area: Rect) {
        let help_items = if self.deny_input.is_some() {
            vec![("Enter", "confirm deny"), ("Esc", "cancel")]
        } else {
            vec![
                ("a", "approve"),
                ("d", "deny"),
                ("A", "approve all"),
                ("D", "deny all"),
                ("↑↓", "navigate"),
                ("q", "quit"),
            ]
        };

        let spans: Vec<Span> = help_items
            .iter()
            .enumerate()
            .flat_map(|(i, (key, desc))| {
                let mut s = vec![
                    Span::styled(
                        format!(" {} ", key),
                        Style::default().fg(rgb(30, 30, 35)).bg(rgb(140, 180, 255)),
                    ),
                    Span::styled(
                        format!(" {} ", desc),
                        Style::default().fg(rgb(140, 140, 150)),
                    ),
                ];
                if i < help_items.len() - 1 {
                    s.push(Span::raw("  "));
                }
                s
            })
            .collect();

        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    fn render_empty(&self, frame: &mut Frame, area: Rect) {
        let outer = Block::default()
            .title(" Permissions ")
            .title_style(
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(rgb(80, 80, 90)));
        let inner = outer.inner(area);
        frame.render_widget(outer, area);

        let lines = vec![
            Line::raw(""),
            Line::from(Span::styled(
                "  No pending permission requests.",
                Style::default().fg(rgb(120, 120, 130)),
            )),
            Line::raw(""),
            Line::from(Span::styled(
                "  Press q to quit.",
                Style::default().fg(rgb(80, 80, 90)),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn render_done(&self, frame: &mut Frame, area: Rect) {
        let outer = Block::default()
            .title(" Permissions ")
            .title_style(
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(rgb(80, 80, 90)));
        let inner = outer.inner(area);
        frame.render_widget(outer, area);

        let mut lines = vec![Line::raw("")];

        if self.approved_count > 0 {
            lines.push(Line::from(vec![Span::styled(
                format!("  ✓ {} approved", self.approved_count),
                Style::default().fg(rgb(100, 200, 100)),
            )]));
        }
        if self.denied_count > 0 {
            lines.push(Line::from(vec![Span::styled(
                format!("  ✗ {} denied", self.denied_count),
                Style::default().fg(rgb(255, 100, 100)),
            )]));
        }

        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            "  Done! Press any key to exit.",
            Style::default().fg(rgb(140, 140, 150)),
        )));

        frame.render_widget(Paragraph::new(lines), inner);
    }
}

fn detail_height(total: u16) -> u16 {
    let min_list = 5;
    let help = 1;
    let separators = 2;
    let available = total.saturating_sub(min_list + help + separators);
    available.clamp(4, 16)
}
