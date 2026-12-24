// Purpose: Measure the picker content and divide the row width between its columns.
// Invariants: The model column takes the width that the other columns leave.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/picker_columns.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
use super::account_entries::{
    account_inline_interactive_state_label, account_picker_entry_title,
    account_picker_shows_provider_badge,
};
use super::labels::{
    display_width, picker_entry_display_name, route_detail_display_text, route_method_display,
    route_provider_display,
};

pub(super) fn picker_header_count_str(filtered_count: usize, total: usize) -> String {
    if filtered_count == total {
        format!(" ({})", total)
    } else {
        format!(" ({}/{})", filtered_count, total)
    }
}

/// Cells kept for the route detail and the two-cell gap before it. Zero when no
/// entry has a detail or `spare` leaves too little room to read one.
fn picker_detail_reserve(picker: &crate::tui::InlineInteractiveState, spare: usize) -> usize {
    const WIDTH_SCAN_LIMIT: usize = 200;
    const MIN_USEFUL_WIDTH: usize = 10;
    let wanted = picker
        .filtered
        .iter()
        .take(WIDTH_SCAN_LIMIT)
        .filter_map(|&fi| picker.entries[fi].active_option())
        .filter_map(|route| route_detail_display_text(&route.detail, !route.available))
        .map(|detail| display_width(&detail) + 2)
        .max()
        .unwrap_or(0);
    if spare < wanted.min(MIN_USEFUL_WIDTH) {
        0
    } else {
        wanted.min(spare)
    }
}

pub(super) fn picker_render_width(
    picker: &crate::tui::InlineInteractiveState,
    max_width: usize,
) -> usize {
    let marker_width = 3usize;
    let is_preview = picker.preview;
    const WIDTH_SCAN_LIMIT: usize = 200;

    if picker.uses_compact_navigation() {
        let show_provider_badge = account_picker_shows_provider_badge(picker);
        let mut max_title_len = display_width("ACCOUNT");
        let mut max_state_len = display_width("STATE");

        for &fi in &picker.filtered {
            let entry = &picker.entries[fi];
            let (title, _) = account_picker_entry_title(entry, show_provider_badge);
            max_title_len = max_title_len.max(display_width(title.as_str()));
            max_state_len =
                max_state_len.max(display_width(account_inline_interactive_state_label(entry)));
        }

        let state_width = (max_state_len + 1).clamp(7, 10);
        let min_title_width = max_title_len.clamp(8, 10);
        let title_cap = if picker.kind == crate::tui::PickerKind::Account {
            max_title_len
        } else if show_provider_badge {
            42
        } else {
            34
        };
        let budget = max_width.saturating_sub(marker_width + state_width);
        let title_width = max_title_len
            .min(title_cap)
            .min(budget.max(min_title_width.min(budget)));

        return (marker_width + title_width + state_width).min(max_width);
    }

    let count_str = picker_header_count_str(picker.filtered.len(), picker.entries.len());
    let mut max_model_len = display_width(picker.primary_label());
    let mut max_provider_len = display_width(picker.secondary_label(is_preview));
    let mut max_via_len =
        display_width(picker.tertiary_label()) + display_width(count_str.as_str());

    for &fi in picker.filtered.iter().take(WIDTH_SCAN_LIMIT) {
        let entry = &picker.entries[fi];
        max_model_len = max_model_len.max(display_width(picker_entry_display_name(entry).as_str()));
        if let Some(route) = entry.active_option() {
            let provider_label = route_provider_display(&route.provider, &route.api_method);
            let provider_label = if entry.option_count() > 1 {
                format!("{} ({})", provider_label, entry.option_count())
            } else {
                provider_label
            };
            max_provider_len = max_provider_len.max(display_width(provider_label.as_str()));
            max_via_len = max_via_len.max(display_width(&route_method_display(route)));
        }
    }

    let mut provider_width = max_provider_len + 1;
    let mut via_width = max_via_len + 1;
    let model_cap = if picker.kind == crate::tui::PickerKind::Model {
        max_width
    } else if is_preview {
        42
    } else {
        56
    };
    let min_model_width = max_model_len.clamp(6, 16);

    let budget = max_width.saturating_sub(marker_width);
    if provider_width + via_width + min_model_width > budget {
        let provider_floor = 8usize.min(provider_width);
        let via_floor = 4usize.min(via_width);

        let provider_reduction = (provider_width + via_width + min_model_width)
            .saturating_sub(budget)
            .min(provider_width.saturating_sub(provider_floor));
        provider_width = provider_width.saturating_sub(provider_reduction);

        let via_reduction = (provider_width + via_width + min_model_width)
            .saturating_sub(budget)
            .min(via_width.saturating_sub(via_floor));
        via_width = via_width.saturating_sub(via_reduction);
    }

    let model_budget = budget.saturating_sub(provider_width + via_width);
    let model_width = max_model_len
        .min(model_cap)
        .min(model_budget.max(min_model_width.min(model_budget)));

    let content_width = marker_width + provider_width + via_width + model_width;
    content_width + picker_detail_reserve(picker, max_width.saturating_sub(content_width))
}

/// Column widths of the bordered picker table, fitted to the box interior.
pub(super) struct PickerColumns {
    pub(super) marker_width: usize,
    pub(super) provider_width: usize,
    pub(super) via_width: usize,
    pub(super) model_width: usize,
    pub(super) account_title_width: usize,
    pub(super) account_state_width: usize,
    pub(super) detail_width: usize,
    pub(super) show_account_provider_badge: bool,
}

/// Measure the visible entries and fit the table columns into `width` cells.
pub(super) fn fit_picker_columns(
    picker: &crate::tui::InlineInteractiveState,
    count_str: &str,
    width: usize,
) -> PickerColumns {
    let is_preview = picker.preview;
    let is_account_picker = picker.uses_compact_navigation();
    let marker_width = 3usize;
    const WIDTH_SCAN_LIMIT: usize = 200;

    let show_account_provider_badge =
        is_account_picker && account_picker_shows_provider_badge(picker);
    let mut max_provider_len = display_width(picker.secondary_label(is_preview));
    let mut max_via_len = display_width(picker.tertiary_label()) + display_width(count_str);
    let mut max_model_len = display_width(picker.primary_label());
    let mut max_account_title_len = display_width("ACCOUNT");
    let mut max_account_state_len = display_width("STATE");
    for &fi in picker.filtered.iter().take(WIDTH_SCAN_LIMIT) {
        let entry = &picker.entries[fi];
        let route = entry.active_option();
        max_model_len = max_model_len.max(display_width(&picker_entry_display_name(entry)));
        if let Some(r) = route {
            max_provider_len = max_provider_len.max(display_width(r.provider.as_str()));
            max_via_len = max_via_len.max(display_width(&route_method_display(r)));
        }
        if is_account_picker {
            let (title, _) = account_picker_entry_title(entry, show_account_provider_badge);
            max_account_title_len = max_account_title_len.max(display_width(title.as_str()));
            max_account_state_len = max_account_state_len
                .max(display_width(account_inline_interactive_state_label(entry)));
        }
    }
    max_provider_len = max_provider_len.max(8);
    max_via_len = max_via_len.max(3);

    let mut provider_width = (max_provider_len + 1).max(8);
    let mut via_width = (max_via_len + 1).max(6);
    if !is_account_picker {
        let min_model_width = max_model_len.clamp(6, 16);
        let needed = marker_width + provider_width + via_width + min_model_width;
        if needed > width {
            let provider_floor = 8usize.min(provider_width);
            let via_floor = 6usize.min(via_width);
            let provider_reduction = needed
                .saturating_sub(width)
                .min(provider_width.saturating_sub(provider_floor));
            provider_width = provider_width.saturating_sub(provider_reduction);
            let still_needed = marker_width + provider_width + via_width + min_model_width;
            let via_reduction = still_needed
                .saturating_sub(width)
                .min(via_width.saturating_sub(via_floor));
            via_width = via_width.saturating_sub(via_reduction);
        }
    }
    let account_state_width = (max_account_state_len + 1).clamp(7, 10);
    let account_title_width = width.saturating_sub(marker_width + account_state_width);
    let fixed_width = marker_width + provider_width + via_width;
    // Account rows stay compact and show no detail.
    let detail_reserve = if is_account_picker {
        0
    } else {
        picker_detail_reserve(picker, width.saturating_sub(fixed_width + max_model_len))
    };
    let model_width = width.saturating_sub(fixed_width + detail_reserve);
    let detail_width = detail_reserve.saturating_sub(2);

    PickerColumns {
        marker_width,
        provider_width,
        via_width,
        model_width,
        account_title_width,
        account_state_width,
        detail_width,
        show_account_provider_badge,
    }
}
