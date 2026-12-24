// Purpose: Draw the activity note, todo titles and prerequisite count of a lane.
// Invariants: A note never repeats a todo title, and a row stays within its width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages/lane_row.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/item_rows.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
use super::*;

/// No tool event or token for this long reads as "quiet" (amber).
const QUIET_AFTER_SECS: u64 = 120;

/// Lane-end note: the worker's current intent and how long since it last did
/// anything, e.g. `running justrust test · 12s`. Past [`QUIET_AFTER_SECS`]
/// the age reads `quiet 3m` in amber. Failed / blocked workers say so.
pub(super) fn lane_note_spans(
    lane_todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
) -> Vec<Span<'static>> {
    if lane_todos
        .iter()
        .any(|todo| crate::todo::todo_requires_user_auth(todo))
    {
        return vec![Span::styled(
            "Needs your login",
            Style::default().fg(rgb(225, 165, 90)),
        )];
    }
    let meta = Style::default().fg(todo_meta_color());
    let assigned: Vec<&TodoCardAgent> = lane_todos
        .iter()
        .filter(|todo| !is_done(todo))
        .filter_map(|todo| todo.assigned_to.as_deref())
        .filter_map(|assigned| agents.iter().find(|agent| agent.matches(assigned)))
        .collect();
    if assigned.iter().any(|agent| agent.live_status.is_some()) {
        return Vec::new(); // The shared processing line below owns live status.
    }
    if let Some(agent) = assigned
        .iter()
        .find(|agent| matches!(agent.status.as_str(), "failed" | "crashed"))
    {
        let reason = agent
            .activity
            .clone()
            .filter(|activity| !activity_matches_title(activity, lane_todos))
            .unwrap_or_else(|| "failed".into());
        return vec![
            Span::styled(
                format!("✗ {reason}"),
                Style::default().fg(todo_failure_color()),
            ),
            Span::styled(" · swarm retry", Style::default().fg(todo_meta_color())),
        ];
    }
    if let Some(agent) = assigned
        .iter()
        .find(|agent| matches!(agent.status.as_str(), "blocked" | "waiting_network"))
    {
        let reason = agent
            .activity
            .clone()
            .filter(|activity| !activity_matches_title(activity, lane_todos))
            .unwrap_or_else(|| "needs input".into());
        return vec![Span::styled(
            format!("⏸ {reason}"),
            Style::default().fg(rgb(225, 165, 90)),
        )];
    }
    if let Some(agent) = assigned.iter().find(|agent| agent.status == "waiting") {
        let reason = agent.wait_reason.as_deref().unwrap_or("waiting");
        let mut note = reason
            .lines()
            .next()
            .unwrap_or("waiting")
            .trim()
            .to_string();
        if let Some(age) = agent.wait_age_secs.filter(|age| *age >= 2) {
            note.push_str(&format!(
                " · {}",
                jcode_tui_render::swarm_gallery::humanize_age(age)
            ));
        }
        return vec![Span::styled(note, Style::default().fg(rgb(225, 165, 90)))];
    }
    let Some(agent) = lane_live_agent(lane_todos, agents) else {
        // Gateway exit can precede the coordinator closing its own task.
        return assigned
            .iter()
            .filter(|agent| {
                agent.session_id.starts_with("gateway-swarm:::")
                    && matches!(agent.status.as_str(), "completed" | "stopped")
            })
            .find_map(|agent| agent.activity.clone())
            .map_or_else(Vec::new, |note| vec![Span::styled(note, meta)]);
    };
    let mut spans = Vec::new();
    if let Some(activity) = agent
        .activity
        .as_deref()
        .filter(|a| !a.trim().is_empty() && !activity_matches_title(a, lane_todos))
    {
        spans.push(Span::styled(activity.to_string(), meta));
    }
    let age = agent.activity_age_secs.or(agent.age_secs);
    if let Some(age) = age {
        let sep = if spans.is_empty() { "" } else { " · " };
        if age >= QUIET_AFTER_SECS {
            spans.push(Span::styled(sep, meta));
            spans.push(Span::styled(
                format!(
                    "quiet {}",
                    jcode_tui_render::swarm_gallery::humanize_age(age)
                ),
                Style::default().fg(rgb(225, 165, 90)),
            ));
        } else if age >= 2 {
            spans.push(Span::styled(
                format!(
                    "{sep}{}",
                    jcode_tui_render::swarm_gallery::humanize_age(age)
                ),
                meta,
            ));
        }
    }
    spans
}

/// Titles never shrink below this many cells before earlier finished titles
/// are dropped to make room.
const MIN_TITLE_CELLS: usize = 8;

/// A lane's titles in order (`a, b, c`), coloured by status, each capped to a
/// fair share of the row so every task stays visible.
pub(super) fn lane_titles_spans(
    lane_todos: &[&crate::todo::TodoItem],
    width: usize,
) -> Vec<Span<'static>> {
    let comma = || Span::styled(", ", Style::default().fg(rgb(105, 100, 135)));
    let title = |todo: &crate::todo::TodoItem| -> Span<'static> {
        // Index 2 is the title. Trailing spans (blocker suffix) are shown in
        // the blocked footer; budgets below are sized from the title width.
        todo_card_item_spans(todo, false)
            .into_iter()
            .nth(2)
            .unwrap_or_else(|| Span::raw(todo.content.clone()))
    };
    // Every shown title gets a fair share of the row, so a long first title
    // cannot push the rest off screen. Short titles give their spare cells to
    // longer ones. Leading finished titles drop first when even the minimum
    // share does not fit (the dot strip still counts them).
    let fit = |items: &[&crate::todo::TodoItem]| -> Option<Vec<Span<'static>>> {
        let n = items.len();
        let budget = width.checked_sub(2 * n.saturating_sub(1))?;
        let natural: Vec<usize> = items.iter().map(|t| t.content.width()).collect();
        let mut caps = natural.clone();
        if natural.iter().sum::<usize>() > budget {
            let mut sorted = natural.clone();
            sorted.sort_unstable();
            let mut remaining = budget;
            let mut cap = 0;
            for (i, w) in sorted.iter().enumerate() {
                let share = remaining / (n - i);
                if *w <= share {
                    remaining -= w;
                } else {
                    cap = share;
                    break;
                }
            }
            if cap < MIN_TITLE_CELLS.min(*natural.iter().max().unwrap_or(&0)) {
                return None;
            }
            caps = natural.iter().map(|w| (*w).min(cap)).collect();
        }
        let mut spans = Vec::new();
        for (i, (todo, cap)) in items.iter().zip(caps).enumerate() {
            if i > 0 {
                spans.push(comma());
            }
            let mut span = title(todo);
            if span.content.width() > cap {
                span.content = format!(
                    "{}…",
                    truncate_to_width(&span.content, cap.saturating_sub(1))
                )
                .into();
            }
            spans.push(span);
        }
        Some(spans)
    };
    let done_prefix = lane_todos.iter().take_while(|todo| is_done(todo)).count();
    let max_skip = done_prefix.min(lane_todos.len().saturating_sub(1));
    for skip in 0..=max_skip {
        if let Some(spans) = fit(&lane_todos[skip..]) {
            return spans;
        }
    }
    // Still too narrow: show the active-most tail and cut it.
    let spans = fit(&lane_todos[max_skip..max_skip + 1])
        .unwrap_or_else(|| vec![title(lane_todos[max_skip])]);
    super::super::truncate_line_with_ellipsis_to_width(&Line::from(spans), width).spans
}

/// Count satisfied explicit lane prerequisites. Missing IDs remain unsatisfied.
pub(super) fn lane_prerequisite_progress(
    items: &[&crate::todo::TodoItem],
    todos: &[&crate::todo::TodoItem],
) -> Option<(usize, usize)> {
    let mut ids = std::collections::HashSet::new();
    let mut explicit = false;
    for item in items {
        if let Some(after) = &item.lane_after {
            explicit = true;
            ids.extend(after.iter().map(String::as_str));
        }
    }
    explicit.then(|| {
        let complete = ids
            .iter()
            .filter(|id| {
                todos
                    .iter()
                    .any(|todo| todo.id == **id && todo.status == "completed")
            })
            .count();
        (complete, ids.len())
    })
}
