// Purpose: Filter login providers, handle keyboard and mouse selection and prepare account details.
// Invariants: Match numeric filters by index prefix and require every search term to occur in provider metadata.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/login_picker/render.rs
// ├── crates/jcode-tui/src/tui/login_picker/tests.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/login_picker/render.rs
// ├── crates/jcode-tui/src/tui/login_picker/tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// └── src/bin/tui_bench/tui_state.rs
use crate::auth::AuthState;
use crate::provider_catalog::LoginProviderDescriptor;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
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

#[derive(Debug, Clone)]
pub struct LoginPickerItem {
    pub index: usize,
    pub provider: LoginProviderDescriptor,
    pub auth_state: AuthState,
    pub method_detail: String,
}

impl LoginPickerItem {
    pub fn new(
        index: usize,
        provider: LoginProviderDescriptor,
        auth_state: AuthState,
        method_detail: impl Into<String>,
    ) -> Self {
        Self {
            index,
            provider,
            auth_state,
            method_detail: method_detail.into(),
        }
    }

    fn matches_filter(&self, filter: &str) -> bool {
        let trimmed = filter.trim();
        if trimmed.is_empty() {
            return true;
        }

        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            return self.index.to_string().starts_with(trimmed);
        }

        let haystack = format!(
            "{} {} {} {} {} {} {} {} {}",
            self.index,
            self.provider.id,
            self.provider.display_name,
            self.provider.aliases.join(" "),
            self.provider.auth_kind.label(),
            self.provider.menu_detail,
            self.status_label(),
            self.method_detail,
            if self.provider.recommended {
                "recommended"
            } else {
                ""
            }
        )
        .to_lowercase();

        trimmed
            .split_whitespace()
            .all(|needle| haystack.contains(&needle.to_lowercase()))
    }

    fn status_label(&self) -> &'static str {
        match self.auth_state {
            AuthState::Available => "configured",
            AuthState::Expired => "needs attention",
            AuthState::NotConfigured => "not set up",
        }
    }

    fn status_icon(&self) -> &'static str {
        match self.auth_state {
            AuthState::Available => "✓",
            AuthState::Expired | AuthState::NotConfigured => "✕",
        }
    }

    fn status_color(&self) -> Color {
        match self.auth_state {
            AuthState::Available => Color::Rgb(111, 214, 181),
            AuthState::Expired => Color::Rgb(255, 196, 112),
            AuthState::NotConfigured => Color::Rgb(232, 134, 134),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoginPickerSummary {
    pub ready_count: usize,
    pub attention_count: usize,
    pub setup_count: usize,
    pub recommended_count: usize,
}

#[derive(Debug, Clone)]
pub struct LoginPicker {
    title: String,
    items: Vec<LoginPickerItem>,
    filtered: Vec<usize>,
    selected: usize,
    filter: String,
    summary: LoginPickerSummary,
    last_provider_list_area: Option<Rect>,
}

#[expect(
    clippy::large_enum_variant,
    reason = "execute action carries the selected provider descriptor directly for simple overlay handling"
)]
pub enum OverlayAction {
    Continue,
    Close,
    Execute(LoginProviderDescriptor),
}

impl LoginPicker {
    pub fn with_summary(
        title: impl Into<String>,
        items: Vec<LoginPickerItem>,
        summary: LoginPickerSummary,
    ) -> Self {
        let mut picker = Self {
            title: title.into(),
            items,
            filtered: Vec::new(),
            selected: 0,
            filter: String::new(),
            summary,
            last_provider_list_area: None,
        };
        picker.apply_filter();
        picker
    }

    pub fn debug_memory_profile(&self) -> serde_json::Value {
        let items_estimate_bytes: usize = self.items.iter().map(estimate_item_bytes).sum();
        let filtered_estimate_bytes = self.filtered.capacity() * std::mem::size_of::<usize>();
        let filter_bytes = self.filter.capacity();
        let title_bytes = self.title.capacity();
        let total_estimate_bytes =
            items_estimate_bytes + filtered_estimate_bytes + filter_bytes + title_bytes;

        serde_json::json!({
            "items_count": self.items.len(),
            "filtered_count": self.filtered.len(),
            "selected": self.selected,
            "title_bytes": title_bytes,
            "filter_bytes": filter_bytes,
            "items_estimate_bytes": items_estimate_bytes,
            "filtered_estimate_bytes": filtered_estimate_bytes,
            "total_estimate_bytes": total_estimate_bytes,
        })
    }

    fn selected_item(&self) -> Option<&LoginPickerItem> {
        self.filtered
            .get(self.selected)
            .and_then(|idx| self.items.get(*idx))
    }

    fn visible_window_start(&self, available_items: usize) -> usize {
        self.selected
            .saturating_sub(available_items.saturating_sub(1).min(available_items / 2))
    }

    fn visible_index_for_list_row(&self, row: u16, list_height: u16) -> Option<usize> {
        if self.filtered.is_empty() {
            return None;
        }
        let available_items = (list_height as usize).max(1);
        let start = self.visible_window_start(available_items);
        let visible_idx = start + row as usize;
        (visible_idx < (start + available_items).min(self.filtered.len())).then_some(visible_idx)
    }

    fn apply_filter(&mut self) {
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| item.matches_filter(&self.filter).then_some(idx))
            .collect();
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
    }

    pub fn handle_overlay_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> anyhow::Result<OverlayAction> {
        match code {
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.apply_filter();
                    return Ok(OverlayAction::Continue);
                }
                return Ok(OverlayAction::Close);
            }
            KeyCode::Char('q') if !modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(OverlayAction::Close);
            }
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(OverlayAction::Close);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
            }
            KeyCode::PageUp | KeyCode::Char('K') => {
                self.selected = self.selected.saturating_sub(6);
            }
            KeyCode::PageDown | KeyCode::Char('J') => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 6).min(max);
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.selected = 0;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.filtered.len().saturating_sub(1);
            }
            KeyCode::Backspace => {
                if self.filter.pop().is_some() {
                    self.apply_filter();
                }
            }
            KeyCode::Enter => {
                if let Some(item) = self.selected_item() {
                    return Ok(OverlayAction::Execute(item.provider));
                }
                return Ok(OverlayAction::Close);
            }
            KeyCode::Char(c)
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT) =>
            {
                self.filter.push(c);
                self.apply_filter();
            }
            _ => {}
        }
        Ok(OverlayAction::Continue)
    }

    pub fn handle_overlay_mouse(&mut self, mouse: MouseEvent) {
        let Some(list_inner) = self.last_provider_list_area else {
            return;
        };
        let inside_list = mouse.column >= list_inner.x
            && mouse.column < list_inner.x.saturating_add(list_inner.width)
            && mouse.row >= list_inner.y
            && mouse.row < list_inner.y.saturating_add(list_inner.height);

        match mouse.kind {
            MouseEventKind::ScrollUp if inside_list => {
                self.selected = self.selected.saturating_sub(1);
            }
            MouseEventKind::ScrollDown if inside_list => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
            }
            MouseEventKind::Down(MouseButton::Left) if inside_list => {
                let row = mouse.row.saturating_sub(list_inner.y);
                if let Some(visible_idx) = self.visible_index_for_list_row(row, list_inner.height) {
                    self.selected = visible_idx;
                }
            }
            _ => {}
        }
    }
}

fn estimate_item_bytes(item: &LoginPickerItem) -> usize {
    item.method_detail.capacity()
        + item.provider.id.len()
        + item.provider.display_name.len()
        + item
            .provider
            .aliases
            .iter()
            .map(|value| value.len())
            .sum::<usize>()
        + item.provider.menu_detail.len()
}

fn provider_supports_named_accounts(provider: LoginProviderDescriptor) -> bool {
    matches!(
        provider.target,
        crate::provider_catalog::LoginProviderTarget::Claude
            | crate::provider_catalog::LoginProviderTarget::OpenAi
    )
}

fn account_detail_lines(provider: LoginProviderDescriptor) -> Vec<Line<'static>> {
    match provider.target {
        crate::provider_catalog::LoginProviderTarget::Claude => claude_account_lines(),
        crate::provider_catalog::LoginProviderTarget::OpenAi => openai_account_lines(),
        _ => vec![
            Line::from(vec![Span::styled(
                "Accounts",
                Style::default().fg(MUTED_DARK).bold(),
            )]),
            Line::from(vec![Span::styled(
                "This provider is usually configured as a single credential or env-based login.",
                Style::default().fg(MUTED),
            )]),
        ],
    }
}

fn claude_account_lines() -> Vec<Line<'static>> {
    let accounts = crate::auth::claude::list_accounts().unwrap_or_default();
    let active_label = crate::auth::claude::active_account_label();
    let now_ms = chrono::Utc::now().timestamp_millis();

    let mut lines = vec![Line::from(vec![Span::styled(
        "Accounts",
        Style::default().fg(MUTED_DARK).bold(),
    )])];

    if accounts.is_empty() {
        lines.push(Line::from(vec![Span::styled(
            "No saved Claude accounts yet.",
            Style::default().fg(MUTED),
        )]));
        lines.push(Line::from(vec![
            Span::styled("Add more later with ", Style::default().fg(MUTED_DARK)),
            Span::styled("/accounts claude add", Style::default().fg(Color::White)),
        ]));
        return lines;
    }

    let active = active_label.unwrap_or_else(crate::auth::claude::primary_account_label);
    lines.push(Line::from(vec![Span::styled(
        format!("{} saved · active: {}", accounts.len(), active),
        Style::default().fg(MUTED),
    )]));

    for account in accounts.iter().take(6) {
        let is_active = active == account.label;
        let account_status = if account.expires > now_ms {
            "valid"
        } else {
            "expired"
        };
        let plan = account
            .subscription_type
            .as_deref()
            .unwrap_or("subscription unknown");
        let email = crate::auth::account_store::masked_account_name(account.email.as_deref());
        lines.push(Line::from(vec![
            Span::styled(
                if is_active { "● " } else { "○ " },
                Style::default().fg(if is_active {
                    Color::Rgb(111, 214, 181)
                } else {
                    MUTED
                }),
            ),
            Span::styled(email, Style::default().fg(Color::White)),
            Span::styled(
                format!(" · {account_status} · {plan}"),
                Style::default().fg(MUTED),
            ),
        ]));
    }

    if accounts.len() > 6 {
        lines.push(Line::from(vec![Span::styled(
            format!("+{} more accounts", accounts.len() - 6),
            Style::default().fg(MUTED_DARK),
        )]));
    }

    lines.push(Line::from(vec![
        Span::styled("Manage with ", Style::default().fg(MUTED_DARK)),
        Span::styled("/accounts claude", Style::default().fg(Color::White)),
    ]));
    lines
}

fn openai_account_lines() -> Vec<Line<'static>> {
    let accounts = crate::auth::codex::list_accounts().unwrap_or_default();
    let active_label = crate::auth::codex::active_account_label();
    let now_ms = chrono::Utc::now().timestamp_millis();

    let mut lines = vec![Line::from(vec![Span::styled(
        "Accounts",
        Style::default().fg(MUTED_DARK).bold(),
    )])];

    if accounts.is_empty() {
        lines.push(Line::from(vec![Span::styled(
            "No saved OpenAI accounts yet.",
            Style::default().fg(MUTED),
        )]));
        lines.push(Line::from(vec![
            Span::styled("Add more later with ", Style::default().fg(MUTED_DARK)),
            Span::styled("/accounts openai add", Style::default().fg(Color::White)),
        ]));
        return lines;
    }

    let active = active_label.unwrap_or_else(crate::auth::codex::primary_account_label);
    lines.push(Line::from(vec![Span::styled(
        format!("{} saved · active: {}", accounts.len(), active),
        Style::default().fg(MUTED),
    )]));

    for account in accounts.iter().take(6) {
        let is_active = active == account.label;
        let account_status = match account.expires_at {
            Some(expires_at) if expires_at > now_ms => "valid",
            Some(_) => "expired",
            None => "valid",
        };
        let email = crate::auth::account_store::masked_account_name(account.email.as_deref());
        lines.push(Line::from(vec![
            Span::styled(
                if is_active { "● " } else { "○ " },
                Style::default().fg(if is_active {
                    Color::Rgb(111, 214, 181)
                } else {
                    MUTED
                }),
            ),
            Span::styled(email, Style::default().fg(Color::White)),
            Span::styled(format!(" · {account_status}"), Style::default().fg(MUTED)),
        ]));
    }

    if accounts.len() > 6 {
        lines.push(Line::from(vec![Span::styled(
            format!("+{} more accounts", accounts.len() - 6),
            Style::default().fg(MUTED_DARK),
        )]));
    }

    lines.push(Line::from(vec![
        Span::styled("Manage with ", Style::default().fg(MUTED_DARK)),
        Span::styled("/accounts openai", Style::default().fg(Color::White)),
    ]));
    lines
}

mod render;
#[cfg(test)]
mod tests;
