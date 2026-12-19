// Purpose: Lay out account headers, provider groups, selectable rows, details and confirmation panels.
// Invariants: Share physical row geometry with mouse handling and draw prompt and notice layers after the list.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt.rs
// ├── crates/jcode-tui-account-picker/src/overlay_render.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests.rs
// └── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
use super::*;

impl AccountPicker {
    fn provider_overview_line(&self) -> Line<'static> {
        let mut seen = Vec::new();
        let mut stats: HashMap<String, (String, usize, usize)> = HashMap::new();

        for (index, item) in self.items.iter().enumerate() {
            if !self.item_in_view(index) {
                continue;
            }
            if matches!(item.provider_id.as_str(), "defaults" | "account-flow") {
                continue;
            }
            if !stats.contains_key(&item.provider_id) {
                seen.push(item.provider_id.clone());
                stats.insert(
                    item.provider_id.clone(),
                    (item.provider_label.clone(), 0, 0),
                );
            }
            if let Some((_, accounts, actions)) = stats.get_mut(&item.provider_id) {
                if matches!(action_section(item), ActionSection::Switch) {
                    *accounts += 1;
                } else {
                    *actions += 1;
                }
            }
        }

        let mut spans = vec![Span::styled("Providers ", Style::default().fg(MUTED_DARK))];
        let mut first = true;
        for provider_id in seen {
            let Some((label, accounts, actions)) = stats.get(&provider_id) else {
                continue;
            };
            if !first {
                spans.push(Span::styled(" | ", Style::default().fg(MUTED_DARK)));
            }
            first = false;
            let summary = if *accounts > 0 {
                format!("{} {}", label, account_count_summary(*accounts))
            } else {
                format!(
                    "{} {} control{}",
                    label,
                    actions,
                    if *actions == 1 { "" } else { "s" }
                )
            };
            spans.push(Span::styled(summary, provider_style(&provider_id)));
        }
        if first {
            spans.push(Span::styled(
                "No providers available",
                Style::default().fg(MUTED),
            ));
        }
        Line::from(spans)
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let compact = frame.area().height < 24 || frame.area().width < 70;
        let area = if compact {
            frame.area()
        } else {
            centered_rect(OVERLAY_PERCENT_X, OVERLAY_PERCENT_Y, frame.area())
        };

        let block = Block::default()
            .title(format!(" {} ", self.navigation_title()))
            .title_bottom(Line::from(vec![
                hotkey(" Enter "),
                Span::styled(
                    if self.view == AccountPickerView::Accounts {
                        " open  "
                    } else {
                        " run  "
                    },
                    Style::default().fg(MUTED_DARK),
                ),
                hotkey(" Up/Down "),
                Span::styled(" navigate  ", Style::default().fg(MUTED_DARK)),
                hotkey(" Click "),
                Span::styled(" select  ", Style::default().fg(MUTED_DARK)),
                hotkey(" type "),
                Span::styled(" filter  ", Style::default().fg(MUTED_DARK)),
                hotkey(" Esc "),
                Span::styled(" clear / back / close ", Style::default().fg(MUTED_DARK)),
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
        if compact {
            let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(inner);
            frame.render_widget(
                Paragraph::new(format!("Filter: {} | Ctrl+D default", self.filter)),
                rows[0],
            );
            self.render_action_list(frame, rows[1]);
            self.render_removal_confirmation(frame, inner);
            self.render_prompt_and_notice(frame, inner);
            return;
        }
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(7),
                Constraint::Min(10),
                Constraint::Length(2),
            ])
            .split(inner);

        self.render_header(frame, rows[0]);

        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(rows[1]);

        self.render_action_list(frame, body[0]);
        self.render_detail_pane(frame, body[1]);

        let footer = Paragraph::new(Line::from(vec![
            Span::styled("Focus ", Style::default().fg(MUTED_DARK)),
            Span::styled(
                "Ctrl+D: default for new/unpinned windows. Left/Right: provider groups. Home/End, PageUp/PageDown: navigate. Type to search.",
                Style::default().fg(MUTED),
            ),
        ]));
        frame.render_widget(footer, rows[2]);
        self.render_removal_confirmation(frame, inner);
        self.render_prompt_and_notice(frame, inner);
    }

    fn render_removal_confirmation(&self, frame: &mut Frame, area: Rect) {
        let Some(target) = self
            .removal_confirmation
            .and_then(|index| self.items.get(index))
        else {
            return;
        };
        let replacing = matches!(target.command, AccountPickerCommand::Replace { .. });
        let exact_target = match &target.command {
            AccountPickerCommand::Replace { label, .. }
            | AccountPickerCommand::Remove { label, .. } => {
                format!("{} account `{label}`", target.provider_label)
            }
            AccountPickerCommand::SubmitInput(input) => input.clone(),
            _ => return,
        };
        let area = centered_rect(90, 65, area);
        frame.render_widget(Clear, area);
        let block = Block::bordered()
            .title(if replacing {
                " Confirm replacement "
            } else {
                " Confirm removal "
            })
            .border_style(Style::default().fg(Color::Red));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let message = if replacing {
            format!(
                "Replace login for {exact_target}?\nThe old login remains until OAuth succeeds. A different identity is allowed.\n\ny: confirm replacement\nEsc: cancel\nEnter does not replace. Navigation, search or mouse cancels."
            )
        } else {
            format!(
                "Remove {exact_target}?\n\ny: confirm removal\nEsc: cancel\nEnter does not delete. Navigation, search or mouse cancels."
            )
        };
        frame.render_widget(
            Paragraph::new(message)
                .wrap(Wrap { trim: false })
                .style(Style::default().fg(Color::White).bg(PANEL_BG)),
            inner,
        );
    }

    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let block = Block::default()
            .title(Span::styled(
                " Overview ",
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
                        "type provider or account name".to_string()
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
                    format!("  -  {} results", self.filtered.len()),
                    Style::default().fg(MUTED_DARK),
                ),
            ]),
            self.provider_overview_line(),
            self.summary_line(),
            self.defaults_line(),
        ];

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    pub(super) fn render_action_list(&mut self, frame: &mut Frame, area: Rect) {
        let list_title = match self.view {
            AccountPickerView::Accounts => "Saved accounts",
            AccountPickerView::Account(_) => "Account actions",
            AccountPickerView::ProviderSettings => "Provider settings",
            AccountPickerView::Flat => "Providers & Quick Actions",
        };
        let title = format!(
            " {list_title} ({}/{}) ",
            if self.filtered.is_empty() {
                0
            } else {
                self.selected + 1
            },
            self.filtered.len()
        );
        let block = Block::default()
            .title(Span::styled(
                title,
                Style::default().fg(Color::White).bold(),
            ))
            .borders(Borders::ALL)
            .style(Style::default().bg(PANEL_BG))
            .border_style(Style::default().fg(PANEL_BORDER_ACTIVE));
        let list_inner = block.inner(area);
        frame.render_widget(block, area);
        self.last_action_list_area = Some(list_inner);

        let mut lines = Vec::new();
        if self.filtered.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matching account or provider actions.",
                Style::default().fg(Color::Gray).italic(),
            )));
            lines.push(Line::from(Span::styled(
                "Try `openai`, `claude`, an account label, `login`, or `default`.",
                Style::default().fg(MUTED),
            )));
        } else {
            for (visible_idx, header) in self.visible_rows(list_inner.height) {
                let idx = self.filtered[visible_idx];
                let item = &self.items[idx];
                let selected = visible_idx == self.selected;

                if header {
                    lines.push(provider_header_line(
                        &item.provider_label,
                        self.filtered_provider_switch_count(&item.provider_id),
                        self.filtered_provider_secondary_count(&item.provider_id),
                        &item.provider_id,
                    ));
                    continue;
                }

                let row_style = if selected {
                    Style::default().bg(SELECTED_BG)
                } else {
                    Style::default()
                };
                let (icon, icon_color) = action_icon(item);
                let badges = render_support::account_badges(item);
                let badge_text: String = badges
                    .iter()
                    .filter_map(|badge| {
                        let badge = match (*badge, list_inner.width) {
                            ("this window", 0..50) | ("pinned", 0..50) => return None,
                            ("this window", 50..72) => "here",
                            ("pinned", 50..72) => "pin",
                            ("default", 0..72) => "def",
                            _ => badge,
                        };
                        Some(format!(" [{badge}]"))
                    })
                    .collect();
                // Keep a remaining-capacity value visible even on a long or
                // active/default account row. Full names and scopes are in Details.
                let quota_width = if matches!(item.command, AccountPickerCommand::Switch { .. }) {
                    17
                } else {
                    0
                };
                let title_width = 22.min(
                    (list_inner.width as usize).saturating_sub(7 + badge_text.len() + quota_width),
                );
                let title = truncate_with_ellipsis(&compact_item_title(item), title_width);
                let meta_width = (list_inner.width as usize)
                    .saturating_sub(7 + Line::from(title.clone()).width())
                    .saturating_sub(badge_text.chars().count());
                let meta = truncate_with_ellipsis(&item.subtitle, meta_width);
                let mut spans = vec![
                    Span::styled(
                        if selected { "> " } else { "  " },
                        row_style.fg(Color::White),
                    ),
                    Span::styled(format!("{} ", icon), row_style.fg(icon_color).bold()),
                    Span::styled(title, row_style.fg(Color::White)),
                ];
                if !badge_text.is_empty() {
                    spans.push(Span::styled(
                        badge_text,
                        row_style.fg(Color::Rgb(110, 214, 158)),
                    ));
                }
                spans.push(Span::styled(" - ", row_style.fg(MUTED_DARK)));
                spans.push(Span::styled(meta, row_style.fg(MUTED)));
                lines.push(Line::from(spans));
            }
        }

        // Each logical row must occupy exactly one physical line for mouse mapping.
        frame.render_widget(Paragraph::new(lines), list_inner);
    }

    fn summary_line(&self) -> Line<'static> {
        if let Some(summary) = &self.summary {
            let mut spans = vec![
                metric_span("ready", summary.ready_count, Color::Rgb(110, 214, 158)),
                Span::raw("  "),
                metric_span(
                    "attention",
                    summary.attention_count,
                    Color::Rgb(255, 192, 120),
                ),
                Span::raw("  "),
                metric_span("setup", summary.setup_count, Color::Rgb(160, 168, 188)),
                Span::raw("  "),
                metric_span(
                    "providers",
                    summary.provider_count,
                    Color::Rgb(140, 176, 255),
                ),
            ];
            if summary.named_account_count > 0 {
                spans.push(Span::raw("  "));
                spans.push(metric_span(
                    "accounts",
                    summary.named_account_count,
                    Color::Rgb(196, 170, 255),
                ));
            }
            return Line::from(spans);
        }

        Line::from(vec![Span::styled(
            format!("{} actions available", self.filtered.len()),
            Style::default().fg(MUTED),
        )])
    }

    fn defaults_line(&self) -> Line<'static> {
        let Some(summary) = &self.summary else {
            return Line::from(vec![Span::styled(
                "Type to narrow actions by provider, account label, or setting.",
                Style::default().fg(MUTED),
            )]);
        };

        let provider = summary.default_provider.as_deref().unwrap_or("auto");
        let model = summary
            .default_model
            .as_deref()
            .unwrap_or("provider default");

        Line::from(vec![
            Span::styled("Defaults ", Style::default().fg(MUTED_DARK)),
            Span::styled("provider ", Style::default().fg(MUTED_DARK)),
            Span::styled(provider.to_string(), Style::default().fg(Color::White)),
            Span::styled("  -  model ", Style::default().fg(MUTED_DARK)),
            Span::styled(model.to_string(), Style::default().fg(Color::White)),
        ])
    }
}
