// Purpose: Own selection, menu, prompt and confirmation state and map visible provider groups to rows.
// Invariants: Exclude group headers from mouse targets and keep prompt contents out of Debug output.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/overlay/profile.rs
// ├── crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt.rs
// ├── crates/jcode-tui-account-picker/src/overlay_render.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests.rs
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay/details.rs
// ├── crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/overlay/profile.rs
// ├── crates/jcode-tui-account-picker/src/overlay/render.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
};
use std::collections::HashMap;

use crate::{AccountPickerCommand, AccountPickerItem, AccountPickerSummary, AccountProviderKind};

mod details;
mod input;
#[path = "overlay_navigation.rs"]
mod navigation;
mod profile;
#[path = "overlay_prompt.rs"]
mod prompt;
mod render;
#[path = "overlay_render.rs"]
mod render_support;
use render_support::{
    ActionSection, MUTED_DARK, account_count_summary, account_is_active, action_icon,
    action_kind_badge, action_kind_help, action_section, centered_rect, command_preview,
    compact_item_title, hotkey, metric_span, provider_header_line, provider_style,
    truncate_with_ellipsis,
};

const PANEL_BG: Color = Color::Rgb(24, 28, 40);
const PANEL_BORDER: Color = Color::Rgb(90, 95, 110);
const PANEL_BORDER_ACTIVE: Color = Color::Rgb(120, 140, 190);
const SECTION_BORDER: Color = Color::Rgb(70, 78, 94);
const SELECTED_BG: Color = Color::Rgb(38, 42, 56);
const MUTED: Color = Color::Rgb(140, 146, 163);
const OVERLAY_PERCENT_X: u16 = 88;
const OVERLAY_PERCENT_Y: u16 = 74;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccountPickerView {
    Flat,
    Accounts,
    Account(usize),
    ProviderSettings,
}

#[derive(Debug, Clone)]
pub struct AccountPicker {
    title: String,
    items: Vec<AccountPickerItem>,
    filtered: Vec<usize>,
    selected: usize,
    filter: String,
    summary: Option<AccountPickerSummary>,
    last_action_list_area: Option<Rect>,
    removal_confirmation: Option<usize>,
    view: AccountPickerView,
    account_list_position: Option<(String, usize)>,
    manager_scope: Option<Option<String>>,
    prompt: Option<AccountPrompt>,
    notice: Option<(String, bool)>,
}

pub enum OverlayAction {
    Continue,
    Close,
    Execute(AccountPickerCommand),
    SubmitPrompt(String),
    CancelPrompt,
}

/// Debug deliberately omits all prompt text, including OAuth codes.
#[derive(Clone)]
struct AccountPrompt {
    title: String,
    body: String,
    input: String,
    cursor: usize,
    sensitive: bool,
    waiting: bool,
}

impl std::fmt::Debug for AccountPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountPrompt")
            .field("sensitive", &self.sensitive)
            .field("waiting", &self.waiting)
            .finish_non_exhaustive()
    }
}

impl AccountPicker {
    fn selected_item(&self) -> Option<&AccountPickerItem> {
        self.filtered
            .get(self.selected)
            .and_then(|idx| self.items.get(*idx))
    }

    /// Refresh row metadata without changing the active filter or selection.
    /// The callback must leave commands and row identity unchanged.
    pub fn update_account_details(&mut self, update: impl FnOnce(&mut [AccountPickerItem])) {
        update(&mut self.items);
    }

    pub fn select_account(&mut self, provider_id: &str, label: Option<&str>) {
        let target = self
            .filtered
            .iter()
            .position(|index| {
                let item = &self.items[*index];
                item.provider_id == provider_id
                    && match &item.command {
                        AccountPickerCommand::Switch { label: target, .. } => {
                            label == Some(target.as_str())
                        }
                        AccountPickerCommand::SubmitInput(input) => label.is_some_and(|label| {
                            input == &format!("/accounts {provider_id} switch {label}")
                        }),
                        _ => false,
                    }
            })
            .or_else(|| {
                self.filtered
                    .iter()
                    .position(|index| action_section(&self.items[*index]) == ActionSection::Switch)
            });
        if let Some(target) = target {
            self.selected = target;
        }
    }

    fn visible_rows(&self, height: u16) -> Vec<(usize, bool)> {
        let capacity = height as usize;
        if capacity == 0 || self.filtered.is_empty() {
            return Vec::new();
        }
        let mut start = self.selected.saturating_sub(capacity / 2);
        loop {
            let mut rows = Vec::new();
            let mut provider = None;
            for index in start..self.filtered.len() {
                let item = &self.items[self.filtered[index]];
                if capacity > 1 && provider != Some(item.provider_id.as_str()) {
                    if rows.len() + 2 > capacity {
                        break;
                    }
                    rows.push((index, true));
                }
                provider = Some(item.provider_id.as_str());
                if rows.len() == capacity {
                    break;
                }
                rows.push((index, false));
            }
            if rows
                .iter()
                .any(|&(index, header)| index == self.selected && !header)
                || start >= self.selected
            {
                return rows;
            }
            start += 1;
        }
    }

    fn visible_index_for_action_row(&self, row: u16, list_height: u16) -> Option<usize> {
        self.visible_rows(list_height)
            .get(row as usize)
            .and_then(|&(index, header)| (!header).then_some(index))
    }

    fn filtered_provider_switch_count(&self, provider_id: &str) -> usize {
        self.filtered
            .iter()
            .filter(|idx| {
                let item = &self.items[**idx];
                item.provider_id == provider_id
                    && matches!(action_section(item), ActionSection::Switch)
            })
            .count()
    }

    fn filtered_provider_secondary_count(&self, provider_id: &str) -> usize {
        self.filtered
            .iter()
            .filter(|idx| {
                let item = &self.items[**idx];
                item.provider_id == provider_id
                    && !matches!(action_section(item), ActionSection::Switch)
            })
            .count()
    }
}

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
