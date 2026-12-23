// Purpose: Build titles, state labels and priority colors for account picker entries.
// Invariants: Provider badges appear only when the list mixes providers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// └── external: ratatui [runtime]
use super::labels::picker_entry_display_name;
use ratatui::prelude::*;

pub(super) fn account_picker_shows_provider_badge(
    picker: &crate::tui::InlineInteractiveState,
) -> bool {
    let mut providers: Vec<&str> = Vec::new();
    for &fi in &picker.filtered {
        let entry = &picker.entries[fi];
        if let Some(route) = entry.options.get(entry.selected_option) {
            let provider = route.provider.trim();
            if !provider.is_empty()
                && !providers
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(provider))
            {
                providers.push(provider);
                if providers.len() > 1 {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn account_picker_entry_title(
    entry: &crate::tui::PickerEntry,
    show_provider_badge: bool,
) -> (String, usize) {
    let display_name = picker_entry_display_name(entry);
    let provider_prefix = if show_provider_badge {
        entry
            .options
            .get(entry.selected_option)
            .map(|route| format!("{} · ", route.provider))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let prefix_chars = provider_prefix.chars().count();
    (format!("{}{}", provider_prefix, display_name), prefix_chars)
}

/// Normalize over the visible effective tiers, not their absolute values. A
/// picker containing only a single tier always gets full brightness.
pub(super) fn account_priority_color(
    base: Color,
    priority: u32,
    priorities: impl Iterator<Item = u32>,
) -> Color {
    let mut tiers: Vec<_> = priorities.collect();
    tiers.sort_unstable();
    tiers.dedup();
    let rank = tiers.binary_search(&priority).unwrap_or(0);
    let dimming = if tiers.len() < 2 {
        0
    } else {
        rank * 40 / (tiers.len() - 1)
    };
    if dimming == 0 {
        return base;
    }
    let (r, g, b) = match base {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => jcode_tui_style::indexed_to_rgb(index),
        _ => return base,
    };
    let scale = |value: u8| (usize::from(value) * (100 - dimming) / 100) as u8;
    Color::Rgb(scale(r), scale(g), scale(b))
}

pub(super) fn account_inline_interactive_state_label(
    entry: &crate::tui::PickerEntry,
) -> &'static str {
    entry.account_state_label().unwrap_or("-")
}
