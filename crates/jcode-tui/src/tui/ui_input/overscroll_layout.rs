// Purpose: Fit the overscroll facts into the available width by shortening them step by step.
// Invariants: The model route is kept longer than the optional facts, and the result fits one row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
use super::overscroll_facts::{
    overscroll_context_percentage, overscroll_format_tokens, overscroll_git_status_spans,
};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Model name color on the overscroll status line.
const OVERSCROLL_MODEL_PINK: Color = Color::Rgb(255, 135, 200);

/// Raw facts for the overscroll status line, before width fitting.
pub(super) struct OverscrollFacts {
    /// Remote machine this session runs on (cloud VM or SSH host).
    pub(super) machine: Option<String>,
    pub(super) dir: Option<String>,
    pub(super) branch: Option<String>,
    pub(super) git: Option<crate::tui::info_widget::GitInfo>,
    pub(super) context: Option<(usize, usize)>,
    pub(super) cost: Option<String>,
    pub(super) account_remaining: Option<u8>,
    pub(super) auth: Option<(&'static str, Color)>,
    pub(super) provider: Option<String>,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    /// Account this window uses (`claude-fox`, `claude-otter (default)`).
    pub(super) account: Option<String>,
}

impl OverscrollFacts {
    pub(super) fn route_width(&self) -> usize {
        use unicode_width::UnicodeWidthStr;
        [
            self.auth.map(|(label, _)| label),
            self.provider.as_deref(),
            self.model.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(|s| s.width() + 1)
        .sum::<usize>()
        .saturating_sub(1)
    }
}

/// Per-fact detail level. 0 is the fullest form. Higher levels are more
/// compact, and the last level of each optional fact hides it.
#[derive(Clone, Copy, Default)]
struct OverscrollLevels {
    machine: u8,
    dir: u8,
    branch: u8,
    git: u8,
    context: u8,
    account_bar: u8,
    context_bar: u8,
    cost: u8,
    model: u8,
    account: u8,
}

/// Compaction ladder, applied one step at a time until the line fits.
///
/// Auth, provider and model are one route. Never discard one of them to
/// preserve ancillary data, even for local sessions or very long paths.
const OVERSCROLL_LADDER: &[fn(&mut OverscrollLevels)] = &[
    |l| l.account_bar = 1, // drop account bar before shortening other facts
    |l| l.context_bar = 1, // keep token counts when the context bar cannot fit
    |l| l.account_bar = 2, // hide remaining allowance, not the provider
    |l| l.git = 1,         // "~3 +1 ?2 ↑1" -> "±6 ↑1"
    |l| l.branch = 1,      // long branch -> 12 chars
    |l| l.context = 1,     // "74k/256k 29%" -> "29%"
    |l| l.git = 2,         // hide git status
    |l| l.branch = 2,      // hide branch
    |l| l.account = 1,
    |l| l.model = 1,   // drop reasoning effort
    |l| l.machine = 1, // "☁ jcode-cloud:" -> "☁ "
    |l| l.dir = 1,     // "~/…/jcode" -> "jcode"
    |l| l.cost = 1,
    |l| l.dir = 2,     // hide the directory and machine together
    |l| l.context = 2, // route alone
];

fn overscroll_fact_spans(
    facts: &OverscrollFacts,
    levels: OverscrollLevels,
) -> Vec<Vec<Span<'static>>> {
    let muted = Style::default().fg(rgb(140, 140, 150));
    let mut out: Vec<Vec<Span<'static>>> = Vec::new();

    let machine_spans = |levels: OverscrollLevels| -> Vec<Span<'static>> {
        let Some(machine) = &facts.machine else {
            return Vec::new();
        };
        let is_serverless = machine.to_ascii_lowercase().starts_with("serverless");
        if is_serverless {
            let icon = Style::default().fg(rgb(142, 134, 178));
            let label = Style::default().fg(rgb(162, 154, 194));
            let mut spans = vec![Span::styled("☁ ", icon)];
            if levels.machine == 0 {
                spans.push(Span::styled(overscroll_truncate_label(machine, 24), label));
                if facts.dir.is_some() {
                    spans.push(Span::styled("  ", muted));
                }
            }
            return spans;
        }
        let cloud = Style::default().fg(rgb(170, 200, 255));
        let mut spans = vec![Span::styled("☁ ", cloud)];
        if levels.machine == 0 {
            spans.push(Span::styled(
                overscroll_truncate_label(machine, 24),
                cloud.bold(),
            ));
            if facts.dir.is_some() {
                spans.push(Span::styled(":", muted));
            }
        }
        spans
    };

    if let Some(dir) = &facts.dir
        && levels.dir < 2
    {
        let label = if levels.dir == 0 {
            dir.clone()
        } else {
            dir.split(" → ")
                .map(|path| path.rsplit('/').find(|seg| !seg.is_empty()).unwrap_or(path))
                .collect::<Vec<_>>()
                .join(" → ")
        };
        let mut group = machine_spans(levels);
        if group.is_empty() {
            group.push(Span::styled(" ", Style::default().fg(rgb(140, 180, 255))));
        }
        group.push(Span::styled(label, muted));
        out.push(group);
    } else if facts.machine.is_some() && levels.dir < 2 {
        out.push(machine_spans(levels));
    }

    if let Some(branch) = &facts.branch {
        let label = match levels.branch {
            0 => Some(branch.clone()),
            1 => Some(overscroll_truncate_label(branch, 12)),
            _ => None,
        };
        if let Some(label) = label {
            out.push(vec![Span::styled(
                format!(" {label}"),
                Style::default().fg(rgb(150, 170, 140)),
            )]);
        }
    }

    if let Some(git) = &facts.git
        && let Some(spans) = overscroll_git_status_spans(git, levels.git)
    {
        out.push(spans);
    }

    if let Some((used, limit)) = facts.context
        && levels.context < 2
    {
        let mut spans = Vec::new();
        if levels.context == 0 {
            spans.push(Span::styled(
                format!(
                    "{}/{} ",
                    overscroll_format_tokens(used),
                    overscroll_format_tokens(limit)
                ),
                muted,
            ));
        }
        if levels.context == 0 && levels.context_bar == 0 {
            let pct = ((used as f64 / limit.max(1) as f64).clamp(0.0, 1.0) * 100.0).round() as u8;
            spans.extend(crate::tui::info_widget::render_inline_limit_bar(
                100 - pct,
                4,
                true,
            ));
        } else {
            spans.push(overscroll_context_percentage(used, limit));
        }
        out.push(spans);
    }

    if let Some(cost) = &facts.cost
        && levels.cost == 0
    {
        out.push(vec![Span::styled(cost.clone(), muted)]);
    }

    if let Some((label, color)) = facts.auth {
        out.push(vec![Span::styled(
            label.to_string(),
            Style::default().fg(color),
        )]);
    }

    if let Some(provider) = &facts.provider {
        let mut group = vec![Span::styled(provider.clone(), muted)];
        if let Some(remaining) = facts.account_remaining
            && levels.account_bar < 2
        {
            let cells = if levels.account_bar == 0 { 4 } else { 0 };
            if cells > 0 {
                group.push(Span::raw(" "));
            }
            group.extend(crate::tui::info_widget::render_inline_limit_bar(
                remaining, cells, false,
            ));
        }
        out.push(group);
    }

    if let Some(model) = &facts.model {
        let mut group = vec![Span::styled(
            model.clone(),
            Style::default().fg(OVERSCROLL_MODEL_PINK).bold(),
        )];
        if levels.model == 0
            && let Some(effort) = &facts.effort
            && !overscroll_model_already_includes_effort(model, effort)
        {
            group.push(Span::styled(format!(" {effort}"), muted));
        }
        if levels.account == 0
            && let Some(account) = &facts.account
        {
            group.push(Span::styled(format!(" · {account}"), muted));
        }
        out.push(group);
    }

    out
}

fn overscroll_is_standard_effort_word(word: &str) -> bool {
    let trimmed = word.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'));
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
}

fn overscroll_model_already_includes_effort(model: &str, effort: &str) -> bool {
    let effort = effort.trim();
    if effort.is_empty() {
        return false;
    }
    let Some(last_word) = model.split_whitespace().last() else {
        return false;
    };
    if last_word.eq_ignore_ascii_case(effort) {
        return true;
    }
    // Models that encode their own thinking/effort level in their name (e.g.
    // "Gemini 4 Neon Low") should never render a second standard effort suffix
    // like "Gemini 4 Neon Low medium". Non-standard sentinels like "swarm"
    // remain visible.
    overscroll_is_standard_effort_word(last_word) && overscroll_is_standard_effort_word(effort)
}

/// Fit the facts into `max_width` by walking the compaction ladder. Returns
/// the spans and whether they fit without last-resort character truncation.
pub(super) fn overscroll_fit_facts(
    facts: &OverscrollFacts,
    max_width: usize,
) -> (Vec<Span<'static>>, bool) {
    use unicode_width::UnicodeWidthStr;
    let render = |levels: OverscrollLevels| {
        let mut out: Vec<Span<'static>> = Vec::new();
        for group in overscroll_fact_spans(facts, levels) {
            if !out.is_empty() {
                out.push(Span::raw(" "));
            }
            out.extend(group);
        }
        out
    };
    let width = |spans: &[Span<'static>]| spans.iter().map(|s| s.content.width()).sum::<usize>();

    let mut levels = OverscrollLevels::default();
    let mut spans = render(levels);
    for step in OVERSCROLL_LADDER {
        if width(&spans) <= max_width {
            return (spans, true);
        }
        step(&mut levels);
        spans = render(levels);
    }
    if width(&spans) <= max_width {
        return (spans, true);
    }
    // Only the route is left. Abbreviate the method first, then split the
    // remaining cells between provider and model instead of cutting off the
    // entire model when the provider has a long display name.
    if facts.auth.is_some_and(|(label, _)| label == "API key") {
        spans[0].content = "API".into();
    }
    if facts.provider.is_some() && facts.model.is_some() {
        let provider = spans.len() - 3;
        let room = max_width.saturating_sub(width(&spans[..provider]) + 1);
        let budget = room.saturating_sub(spans[provider + 2].width().min(room / 2));
        if spans[provider].width() > budget && budget > 0 {
            spans[provider].content =
                overscroll_truncate_label(&spans[provider].content, budget).into();
        }
    }
    let clipped =
        jcode_tui_render::truncate_line_with_ellipsis_to_width(&Line::from(spans), max_width);
    (clipped.spans, false)
}

pub(super) fn overscroll_truncate_label(label: &str, cells: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if label.width() <= cells {
        return label.to_owned();
    }
    jcode_tui_render::truncate_line_with_ellipsis_to_width(&Line::raw(label.to_owned()), cells)
        .to_string()
}
