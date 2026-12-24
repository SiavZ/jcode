// Purpose: Draw the remaining quota and reset time of an account in one row.
// Invariants: Drop reset times and shrink bars before the account name is cut.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_inventory/quota.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// └── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
use super::*;

pub(in crate::tui::ui::header::account_router) fn reset_countdown(at: &str) -> Option<String> {
    let wait = crate::usage::format_reset_time(at);
    // The shared formatter echoes malformed input and returns "now" for a
    // past reset. Neither is a remaining duration, especially on cached rows.
    (wait != at && wait != "now").then_some(wait)
}

pub(in crate::tui::ui::header::account_router) struct Quota {
    bar: Line<'static>,
    used_pct: u8,
    display_used: bool,
    reset: Option<Span<'static>>,
}

impl Quota {
    pub(super) fn new(
        label: &str,
        used_pct: u8,
        resets_at: Option<&str>,
        display_used: bool,
    ) -> Self {
        let mut bar = crate::tui::info_widget::render_usage_limit_bar(
            label,
            used_pct,
            100 - used_pct,
            None,
            22,
            display_used,
        );
        // Inline quotas do not need the info widget's fixed-width label column.
        bar.spans[0].content = format!("{label} ").into();
        let reset = resets_at.and_then(reset_countdown).map(|wait| {
            if used_pct == 100 {
                Span::styled(format!(" · resets in {wait}"), bar.spans[3].style)
            } else {
                Span::styled(format!(" ↻ {wait}"), bar.spans[0].style)
            }
        });
        Self {
            bar,
            used_pct,
            display_used,
            reset,
        }
    }

    fn shrink_bar(&mut self) {
        self.bar.spans.truncate(1);
        self.bar
            .spans
            .extend(crate::tui::info_widget::render_inline_limit_bar(
                100 - self.used_pct,
                3,
                self.display_used,
            ));
    }

    fn fit_reset(&mut self, spare: &mut usize) {
        self.reset = self.reset.take().filter(|reset| reserve(spare, reset));
    }

    pub(in crate::tui::ui::header::account_router) fn into_spans(
        self,
    ) -> impl Iterator<Item = Span<'static>> {
        self.bar.spans.into_iter().chain(self.reset)
    }
}

fn reserve(spare: &mut usize, span: &Span<'_>) -> bool {
    let Some(remaining) = spare.checked_sub(span.width()) else {
        return false;
    };
    *spare = remaining;
    true
}

/// Fit while we still know which window owns each countdown. Never trade
/// another window's label or percentage for a reset, or show half a countdown.
pub(in crate::tui::ui::header::account_router) fn inline_account_row(
    mut row: Line<'static>,
    mut quotas: Vec<Quota>,
    budget: usize,
) -> Line<'static> {
    use unicode_width::UnicodeWidthStr;
    if quotas.is_empty() {
        return row;
    }
    let mut suffix = row.spans.split_off(3);
    let provider = row.spans[2].content.split_whitespace().next().unwrap_or("");
    let min_identity = row.width() - row.spans[2].width() + 1 + provider.width();
    let mut separator = "  ";
    let bars_width = |quotas: &[Quota], gap: &str| {
        quotas
            .iter()
            .map(|q| gap.width() + q.bar.width())
            .sum::<usize>()
    };
    let exhausted_width: usize = quotas
        .iter()
        .filter(|q| q.used_pct == 100)
        .filter_map(|q| q.reset.as_ref())
        .map(Span::width)
        .sum();
    // Shorten the bars before dropping the first useful time or banked count.
    let preferred = if exhausted_width > 0 {
        exhausted_width + suffix.first().map_or(0, Span::width)
    } else {
        quotas
            .iter()
            .find_map(|q| q.reset.as_ref())
            .map_or(0, Span::width)
    };
    let mut width = bars_width(&quotas, separator);
    if min_identity + width > budget || (preferred > 0 && row.width() + width + preferred > budget)
    {
        for quota in &mut quotas {
            quota.shrink_bar();
        }
        width = bars_width(&quotas, separator);
    }
    if min_identity + width + exhausted_width > budget {
        separator = " ";
        for (index, quota) in quotas.iter_mut().enumerate() {
            let spans = &mut quota.bar.spans;
            spans[1].content = "".into();
            spans[2].content = "".into();
            // One explicit convention applies to the whole compact row.
            if index > 0 {
                let percent = spans[3].content.split_whitespace().next().unwrap_or("");
                spans[3].content = percent.to_owned().into();
            }
        }
        width = bars_width(&quotas, separator);
    }

    // An exhausted window can shorten the masked email. Other times use
    // spare space only, after status and banked-reset details.
    let mut spare = budget.saturating_sub(min_identity + width);
    for quota in quotas.iter_mut().filter(|q| q.used_pct == 100) {
        quota.fit_reset(&mut spare);
        width += quota.reset.as_ref().map_or(0, Span::width);
    }
    if row.width() + width > budget {
        let identity_budget = budget.saturating_sub(width + row.width() - row.spans[2].width());
        let identity = &mut row.spans[2];
        identity.content = jcode_tui_render::truncate_line_with_ellipsis_to_width(
            &Line::from(identity.clone()),
            identity_budget,
        )
        .to_string()
        .into();
    }
    spare = budget.saturating_sub(row.width() + width);
    let keep = suffix
        .iter()
        .take_while(|span| reserve(&mut spare, span))
        .count();
    suffix.truncate(keep);
    for mut quota in quotas {
        if quota.used_pct < 100 {
            quota.fit_reset(&mut spare);
        }
        row.spans
            .push(Span::styled(separator, Style::default().fg(dim_color())));
        row.spans.extend(quota.into_spans());
    }
    row.spans.extend(suffix);
    row
}

/// Render every reported quota through the info widget's shared limit renderer.
pub(in crate::tui::ui::header::account_router) fn remaining_bars(
    usage: &crate::usage::AccountUsageSnapshot,
    display_used: bool,
) -> Vec<Quota> {
    // Older daemons sent only one timestamp. As in the startup cache, it
    // identifies a window only when exactly one of the two slots is present.
    let legacy = (usage.five_hour_ratio.is_some() != usage.seven_day_ratio.is_some())
        .then_some(usage.resets_at.as_deref())
        .flatten();
    let windows = [
        (
            usage.five_hour_ratio,
            usage.primary_label.as_deref().unwrap_or("5h"),
            usage.five_hour_resets_at.as_deref().or(legacy),
        ),
        (
            usage.seven_day_ratio,
            usage.secondary_label.as_deref().unwrap_or("7d"),
            usage.seven_day_resets_at.as_deref().or(legacy),
        ),
    ]
    .into_iter()
    .filter_map(|(ratio, label, reset)| Some((ratio?, label, reset)))
    .chain(usage.additional_windows.iter().map(|window| {
        (
            window.usage_ratio,
            window.label.as_str(),
            window.resets_at.as_deref(),
        )
    }));
    let mut rows = Vec::new();
    for (used, window, reset) in windows {
        if !used.is_finite() || !(0.0..=1.0).contains(&used) {
            continue;
        }
        let label = match window {
            "5-hour" | "5-hour window" => "5h",
            "7-day" | "7-day window" => "7d",
            label => label,
        };
        // "0% left" must mean the limit is reached.
        let used_pct = ((used * 100.0).round() as u8).min(if used < 1.0 { 99 } else { 100 });
        let mut quota = Quota::new(label, used_pct, reset, display_used);
        if usage.error.is_some() {
            quota.bar.spans[0].content = format!("{label} stale ").into();
        }
        rows.push(quota);
    }
    rows
}
