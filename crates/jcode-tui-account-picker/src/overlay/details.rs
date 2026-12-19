// Purpose: Show the selected account action or a provider overview with switch targets and related controls.
// Invariants: Prefer account-specific details in a submenu and order active accounts first in the provider overview.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_render.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay/render.rs
// └── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
use super::*;

impl AccountPicker {
    pub(super) fn render_detail_pane(&self, frame: &mut Frame, area: Rect) {
        let title = self
            .selected_item()
            .map(|item| format!(" {} ", item.provider_label))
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
                Paragraph::new("No action selected").style(Style::default().fg(Color::DarkGray)),
                inner,
            );
            return;
        };

        if let AccountPickerView::Account(index) = self.view {
            self.render_account_action_details(frame, inner, index, item);
            return;
        }

        // Usage belongs ahead of the provider's quick-switch/control inventory,
        // which can otherwise push the selected account's totals off-screen.
        if !item.details.is_empty() {
            let mut lines = vec![
                Line::styled(item.title.clone(), Style::default().fg(Color::White).bold()),
                Line::from(if self.view == AccountPickerView::Accounts {
                    "Enter: manage this account."
                } else {
                    "Enter: run action."
                }),
                Line::from(""),
            ];
            for (label, value) in &item.details {
                lines.push(Line::styled(
                    label.clone(),
                    Style::default().fg(Color::White).bold(),
                ));
                lines.extend(
                    value
                        .lines()
                        .map(|line| Line::styled(line.to_string(), Style::default().fg(MUTED))),
                );
                lines.push(Line::from(""));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
            return;
        }

        let provider_items: Vec<&AccountPickerItem> = self
            .items
            .iter()
            .filter(|candidate| candidate.provider_id == item.provider_id)
            .collect();
        let mut account_items: Vec<&AccountPickerItem> = provider_items
            .iter()
            .copied()
            .filter(|candidate| matches!(action_section(candidate), ActionSection::Switch))
            .collect();
        account_items.sort_by(|left, right| {
            account_is_active(right)
                .cmp(&account_is_active(left))
                .then_with(|| compact_item_title(left).cmp(&compact_item_title(right)))
        });
        let mut secondary_items: Vec<&AccountPickerItem> = provider_items
            .iter()
            .copied()
            .filter(|candidate| !matches!(action_section(candidate), ActionSection::Switch))
            .filter(|candidate| candidate.title != item.title)
            .collect();
        secondary_items.sort_by(|left, right| {
            action_section(left)
                .cmp(&action_section(right))
                .then_with(|| compact_item_title(left).cmp(&compact_item_title(right)))
        });
        secondary_items.truncate(6);
        let (kind_label, kind_color) = action_kind_badge(&item.command);

        let mut lines = vec![
            Line::from(vec![
                Span::styled("Provider ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    item.provider_label.clone(),
                    provider_style(&item.provider_id),
                ),
            ]),
            Line::from(vec![
                Span::styled("Saved accounts ", Style::default().fg(MUTED_DARK)),
                Span::styled(
                    account_count_summary(account_items.len()),
                    Style::default().fg(Color::White).bold(),
                ),
            ]),
            Line::from(""),
            Line::from(vec![Span::styled(
                "Quick switch",
                Style::default().fg(MUTED_DARK).bold(),
            )]),
        ];

        if account_items.is_empty() {
            lines.push(Line::from(vec![Span::styled(
                "No saved accounts for this provider yet.",
                Style::default().fg(MUTED),
            )]));
        } else {
            for account in &account_items {
                let is_selected = account.title == item.title;
                let bullet = if account_is_active(account) { "*" } else { "o" };
                let note = if is_selected { "  [selected]" } else { "" };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} ", bullet),
                        Style::default().fg(if account_is_active(account) {
                            Color::Rgb(110, 214, 158)
                        } else {
                            MUTED_DARK
                        }),
                    ),
                    Span::styled(
                        compact_item_title(account),
                        Style::default().fg(Color::White).bold(),
                    ),
                    Span::styled(
                        note.to_string(),
                        Style::default().fg(Color::Rgb(170, 210, 255)),
                    ),
                ]));
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        "  {}",
                        truncate_with_ellipsis(
                            &account.subtitle,
                            inner.width.saturating_sub(3) as usize,
                        )
                    ),
                    Style::default().fg(MUTED),
                )]));
            }
        }

        lines.push(Line::from(""));
        lines.push(Line::from(vec![Span::styled(
            "Selected action",
            Style::default().fg(MUTED_DARK).bold(),
        )]));
        lines.push(Line::from(vec![
            Span::styled(kind_label, Style::default().fg(kind_color).bold()),
            Span::styled(" - ", Style::default().fg(MUTED_DARK)),
            Span::styled(item.title.clone(), Style::default().fg(Color::White).bold()),
        ]));
        lines.push(Line::from(vec![Span::styled(
            item.subtitle.clone(),
            Style::default().fg(MUTED),
        )]));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![Span::styled(
            "Runs",
            Style::default().fg(MUTED_DARK).bold(),
        )]));
        lines.push(Line::from(vec![Span::styled(
            command_preview(&item.command),
            Style::default().fg(Color::White),
        )]));
        lines.push(Line::from(vec![Span::styled(
            action_kind_help(&item.command),
            Style::default().fg(MUTED),
        )]));

        if !secondary_items.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(vec![Span::styled(
                "Other controls",
                Style::default().fg(MUTED_DARK).bold(),
            )]));
            for related in secondary_items {
                lines.push(Line::from(vec![
                    Span::styled("- ", Style::default().fg(MUTED_DARK)),
                    Span::styled(
                        compact_item_title(related),
                        Style::default().fg(Color::White),
                    ),
                ]));
            }
        }

        lines.push(Line::from(""));
        lines.push(Line::from(vec![Span::styled(
            "Press Enter to run this action.",
            Style::default().fg(Color::Rgb(170, 210, 255)),
        )]));

        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }
}
