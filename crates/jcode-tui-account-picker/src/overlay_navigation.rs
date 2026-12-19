// Purpose: Construct the picker, scope menus to the selected account and rebuild provider groups after filtering.
// Invariants: Match account actions by provider and label. Restore the saved filter and selection when leaving a submenu.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_render.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/overlay/profile.rs
// ├── crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests.rs
// └── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
use super::*;

impl AccountPicker {
    pub fn new(title: impl Into<String>, items: Vec<AccountPickerItem>) -> Self {
        Self::with_summary(title, items, AccountPickerSummary::default())
    }

    pub fn with_summary(
        title: impl Into<String>,
        items: Vec<AccountPickerItem>,
        summary: AccountPickerSummary,
    ) -> Self {
        let mut picker = Self {
            title: title.into(),
            items,
            filtered: Vec::new(),
            selected: 0,
            filter: String::new(),
            summary: Some(summary),
            last_action_list_area: None,
            removal_confirmation: None,
            view: AccountPickerView::Flat,
            account_list_position: None,
            manager_scope: None,
            prompt: None,
            notice: None,
        };
        picker.apply_filter();
        picker
    }

    pub(super) fn apply_filter(&mut self) {
        self.removal_confirmation = None;
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                (self.item_in_view(idx) && crate::item_matches_filter(item, &self.filter))
                    .then_some(idx)
            })
            .collect();
        let provider_order = self.provider_order();
        self.filtered.sort_by(|left, right| {
            let left_item = &self.items[*left];
            let right_item = &self.items[*right];

            provider_order
                .get(&left_item.provider_id)
                .cmp(&provider_order.get(&right_item.provider_id))
                .then_with(|| action_section(left_item).cmp(&action_section(right_item)))
                .then_with(|| left_item.title.cmp(&right_item.title))
                .then_with(|| left.cmp(right))
        });
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
    }

    fn provider_order(&self) -> HashMap<String, usize> {
        let mut order = HashMap::new();
        let mut next = 0usize;
        for item in &self.items {
            if order.contains_key(&item.provider_id) {
                continue;
            }
            let rank = if item.provider_id == "defaults" {
                usize::MAX / 2
            } else {
                let current = next;
                next += 1;
                current
            };
            order.insert(item.provider_id.clone(), rank);
        }
        order
    }

    /// Keep the full command catalog, but expose saved accounts before their actions.
    pub fn with_account_menus(mut self) -> Self {
        self.manager_scope.get_or_insert(None);
        let replacements: Vec<_> = self.items.iter().filter_map(|item| {
            let AccountPickerCommand::Switch { provider, label } = &item.command else {
                return None;
            };
            Some(AccountPickerItem::action(
                &item.provider_id, &item.provider_label, "Replace login",
                "Replace this saved login after OAuth succeeds; a different identity is allowed",
                AccountPickerCommand::Replace { provider: provider.clone(), label: label.clone() },
            ))
        }).collect();
        self.items.extend(replacements);
        let defaults: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| {
                let AccountPickerCommand::Switch { provider, label } = &item.command else {
                    return None;
                };
                Some(AccountPickerItem::action(
                    &item.provider_id,
                    &item.provider_label,
                    "Make default",
                    "Use this account for new and unpinned windows",
                    AccountPickerCommand::SetDefault {
                        provider: provider.clone(),
                        label: label.clone(),
                    },
                ))
            })
            .collect();
        self.items.extend(defaults);
        self.items.push(AccountPickerItem::action(
            "account-flow",
            "Accounts",
            "Provider settings",
            "Provider sign-in, diagnostics, and global defaults",
            AccountPickerCommand::OpenProviderSettings,
        ));
        self.view = AccountPickerView::Accounts;
        self.selected = 0;
        self.apply_filter();
        self
    }

    pub(super) fn view_name(&self) -> &'static str {
        match self.view {
            AccountPickerView::Flat => "flat",
            AccountPickerView::Accounts => "accounts",
            AccountPickerView::Account(_) => "account",
            AccountPickerView::ProviderSettings => "provider_settings",
        }
    }

    pub(super) fn item_in_view(&self, index: usize) -> bool {
        let item = &self.items[index];
        match self.view {
            AccountPickerView::Flat => true,
            AccountPickerView::Accounts => {
                action_section(item) == ActionSection::Switch
                    || matches!(
                        item.command,
                        AccountPickerCommand::OpenAddReplaceFlow { .. }
                            | AccountPickerCommand::OpenProviderSettings
                    )
            }
            AccountPickerView::Account(account) => {
                let Some(target) = account_target(&self.items[account].command) else {
                    return false;
                };
                account_target(&item.command) == Some(target)
            }
            AccountPickerView::ProviderSettings => {
                account_target(&item.command).is_none()
                    && action_section(item) != ActionSection::Switch
                    && !matches!(
                        item.command,
                        AccountPickerCommand::OpenAddReplaceFlow { .. }
                            | AccountPickerCommand::OpenProviderSettings
                    )
            }
        }
    }

    pub(super) fn open_selected_menu(&mut self) -> bool {
        if self.view != AccountPickerView::Accounts {
            return false;
        }
        let Some(index) = self.filtered.get(self.selected).copied() else {
            return false;
        };
        let view = match self.items[index].command {
            AccountPickerCommand::Switch { .. } => AccountPickerView::Account(index),
            AccountPickerCommand::OpenProviderSettings => AccountPickerView::ProviderSettings,
            _ => return false,
        };
        self.account_list_position = Some((std::mem::take(&mut self.filter), self.selected));
        self.view = view;
        self.selected = 0;
        self.apply_filter();
        true
    }

    pub(super) fn return_to_account_list(&mut self) -> bool {
        let Some((filter, selected)) = self.account_list_position.take() else {
            return false;
        };
        self.view = AccountPickerView::Accounts;
        self.filter = filter;
        self.selected = selected;
        self.apply_filter();
        true
    }

    pub(super) fn navigation_title(&self) -> String {
        match self.view {
            AccountPickerView::Account(index) => format!(
                "Accounts > {} > {}",
                self.items[index].provider_label,
                compact_item_title(&self.items[index])
            ),
            AccountPickerView::ProviderSettings => "Accounts > Provider settings".to_string(),
            _ => self.title.clone(),
        }
    }

    pub(super) fn render_account_action_details(
        &self,
        frame: &mut Frame,
        area: Rect,
        index: usize,
        action: &AccountPickerItem,
    ) {
        let account = &self.items[index];
        let mut lines = vec![
            Line::styled(
                compact_item_title(account),
                Style::default().fg(Color::White).bold(),
            ),
            Line::styled(
                action.title.clone(),
                Style::default().fg(Color::White).bold(),
            ),
            Line::from("Enter: run action. Esc: back to accounts."),
            Line::from(""),
        ];
        for (label, value) in &account.details {
            lines.push(Line::styled(
                label.clone(),
                Style::default().fg(Color::White).bold(),
            ));
            lines.extend(
                value
                    .lines()
                    .map(|line| Line::styled(line.to_owned(), Style::default().fg(MUTED))),
            );
            lines.push(Line::from(""));
        }
        lines.push(Line::styled(
            account.subtitle.clone(),
            Style::default().fg(MUTED),
        ));
        lines.push(Line::from(action_kind_help(&action.command)));
        lines.push(Line::from(command_preview(&action.command)));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    }
}

fn account_target(command: &AccountPickerCommand) -> Option<(&AccountProviderKind, &str)> {
    match command {
        AccountPickerCommand::Switch { provider, label }
        | AccountPickerCommand::SetDefault { provider, label }
        | AccountPickerCommand::Replace { provider, label }
        | AccountPickerCommand::Login { provider, label }
        | AccountPickerCommand::Rename { provider, label }
        | AccountPickerCommand::Remove { provider, label }
        | AccountPickerCommand::ClaudeCodeCli {
            provider, label, ..
        } => Some((provider, label)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "overlay_navigation_tests.rs"]
mod tests;
