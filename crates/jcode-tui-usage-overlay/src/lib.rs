// Purpose: Filter usage items, preserve the current view across refreshes and interpret overlay keys.
// Invariants: Reapply the search filter before restoring selection by ID and clamp the index to the filtered list.
// Outbound module/file tree:
// crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-tui-usage-overlay/src/providers.rs
// ├── crates/jcode-tui-usage-overlay/src/render.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-tui-usage-overlay/src/providers.rs
// ├── crates/jcode-tui-usage-overlay/src/render.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// └── crates/jcode-tui/src/tui/usage_overlay.rs
#![deny(unsafe_code)]
use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Color;

mod providers;
mod render;
pub use providers::{format_reset_time, format_usage_bar};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum UsageOverlayStatus {
    Loading,
    Good,
    Warning,
    Critical,
    Error,
    Info,
}

impl UsageOverlayStatus {
    pub fn label_for_display(self) -> &'static str {
        self.label()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Good => "healthy",
            Self::Warning => "watch",
            Self::Critical => "high",
            Self::Error => "error",
            Self::Info => "info",
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Loading => Color::Rgb(129, 184, 255),
            Self::Good => Color::Rgb(111, 214, 181),
            Self::Warning => Color::Rgb(255, 196, 112),
            Self::Critical => Color::Rgb(255, 146, 110),
            Self::Error => Color::Rgb(232, 134, 134),
            Self::Info => Color::Rgb(196, 170, 255),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Loading => "◌",
            Self::Good => "●",
            Self::Warning => "▲",
            Self::Critical => "◆",
            Self::Error => "✕",
            Self::Info => "○",
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UsageOverlayItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub status: UsageOverlayStatus,
    pub detail_lines: Vec<String>,
}

impl UsageOverlayItem {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        status: UsageOverlayStatus,
        detail_lines: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            status,
            detail_lines,
        }
    }
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UsageOverlaySummary {
    pub provider_count: usize,
    pub warning_count: usize,
    pub critical_count: usize,
    pub error_count: usize,
    pub session_visible: bool,
}

pub fn item_matches_filter(item: &UsageOverlayItem, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }

    let haystack = format!(
        "{} {} {} {} {}",
        item.id,
        item.title,
        item.subtitle,
        item.status.label(),
        item.detail_lines.join(" ")
    )
    .to_lowercase();

    filter
        .split_whitespace()
        .all(|needle| haystack.contains(&needle.to_lowercase()))
}

#[derive(Debug, Clone)]
pub struct UsageOverlay {
    title: String,
    items: Vec<UsageOverlayItem>,
    filtered: Vec<usize>,
    selected: usize,
    filter: String,
    summary: UsageOverlaySummary,
}

pub enum OverlayAction {
    Continue,
    Close,
}

impl UsageOverlay {
    pub fn loading() -> Self {
        Self::new(
            " Usage ",
            vec![UsageOverlayItem::new(
                "loading",
                "Refreshing usage",
                "Fetching limits from connected providers",
                UsageOverlayStatus::Loading,
                vec![
                    "Fetching usage limits from all connected providers...".to_string(),
                    "".to_string(),
                    "This view will update automatically when the usage report returns."
                        .to_string(),
                ],
            )],
            UsageOverlaySummary::default(),
        )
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

    pub fn new(
        title: impl Into<String>,
        items: Vec<UsageOverlayItem>,
        summary: UsageOverlaySummary,
    ) -> Self {
        let mut overlay = Self {
            title: title.into(),
            items,
            filtered: Vec::new(),
            selected: 0,
            filter: String::new(),
            summary,
        };
        overlay.apply_filter();
        overlay
    }

    pub fn selected_item_title(&self) -> Option<&str> {
        self.selected_item().map(|item| item.title.as_str())
    }

    pub fn replace_preserving_view(&mut self, mut next: Self) {
        let selected_id = self.selected_item().map(|item| item.id.clone());
        next.filter = self.filter.clone();
        next.apply_filter();
        if let Some(selected_id) = selected_id
            && let Some(selected) = next
                .filtered
                .iter()
                .position(|item_idx| next.items[*item_idx].id == selected_id)
        {
            next.selected = selected;
        }
        *self = next;
    }

    pub fn selected_item_detail_text(&self) -> String {
        self.selected_item()
            .map(|item| item.detail_lines.join("\n"))
            .unwrap_or_default()
    }

    fn selected_item(&self) -> Option<&UsageOverlayItem> {
        self.filtered
            .get(self.selected)
            .and_then(|idx| self.items.get(*idx))
    }

    fn apply_filter(&mut self) {
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| item_matches_filter(item, &self.filter).then_some(idx))
            .collect();
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
    }

    pub fn handle_overlay_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<OverlayAction> {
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
}

fn estimate_item_bytes(item: &UsageOverlayItem) -> usize {
    item.id.capacity()
        + item.title.capacity()
        + item.subtitle.capacity()
        + item
            .detail_lines
            .iter()
            .map(|value| value.capacity())
            .sum::<usize>()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_labels_match_display_copy() {
        assert_eq!(UsageOverlayStatus::Good.label_for_display(), "healthy");
        assert_eq!(UsageOverlayStatus::Critical.icon(), "◆");
    }

    #[test]
    fn item_filter_searches_details_and_status() {
        let item = UsageOverlayItem::new(
            "claude",
            "Claude usage",
            "85% used",
            UsageOverlayStatus::Warning,
            vec!["resets tomorrow".to_string()],
        );
        assert!(item_matches_filter(&item, "watch tomorrow"));
        assert!(item_matches_filter(&item, "claude 85"));
        assert!(!item_matches_filter(&item, "openai"));
    }

    #[test]
    fn provider_reports_build_searchable_overlay_items() {
        let overlay = UsageOverlay::from_provider_reports(
            &[jcode_usage_types::ProviderUsage {
                provider_name: "Claude".to_string(),
                limits: vec![jcode_usage_types::UsageLimit {
                    name: "5h".to_string(),
                    usage_percent: 92.0,
                    resets_at: Some("2020-01-01T00:00:00Z".to_string()),
                }],
                extra_info: vec![("plan".to_string(), "max".to_string())],
                hard_limit_reached: false,
                openai_credits: None,
                openai_reset_credits: None,
                anthropic_limit_reset: None,
                error: None,
                oauth_source_key: None,
                last_used_unix_secs: None,
            }],
            false,
            1,
            1,
            false,
        );

        assert_eq!(overlay.selected_item_title(), Some("Claude"));
        let details = overlay.selected_item_detail_text();
        assert!(details.contains("## Limits"));
        assert!(details.contains("5h"));
        assert!(details.contains("now"));
    }

    #[test]
    fn limit_lines_align_bars_to_longest_name() {
        let report = jcode_usage_types::ProviderUsage {
            provider_name: "Cursor Pro".to_string(),
            limits: vec![
                jcode_usage_types::UsageLimit {
                    name: "Included".to_string(),
                    usage_percent: 27.0,
                    resets_at: None,
                },
                jcode_usage_types::UsageLimit {
                    name: "Auto".to_string(),
                    usage_percent: 29.0,
                    resets_at: None,
                },
                jcode_usage_types::UsageLimit {
                    name: "API".to_string(),
                    usage_percent: 2.0,
                    resets_at: None,
                },
            ],
            ..Default::default()
        };
        let lines = providers::provider_detail_lines(&report);
        let bar_columns: Vec<usize> = lines
            .iter()
            .filter_map(|line| line.find(['█', '░']))
            .collect();
        assert_eq!(bar_columns.len(), 3);
        assert!(
            bar_columns.windows(2).all(|pair| pair[0] == pair[1]),
            "bars must start at the same column, got {:?}",
            bar_columns
        );
    }
}
