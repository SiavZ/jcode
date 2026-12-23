// Purpose: Render the saved completion snapshot and refresh its age.
// Invariants: Use the saved completion time, so a resumed report keeps its age.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// └── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
//! Snapshot-based completion reports with compact chat status dots.
use super::*;

#[derive(serde::Deserialize)]
struct Snapshot {
    todo_completion_version: u32,
    #[serde(default)]
    observations: Vec<crate::todo::GateObservation>,
    #[serde(default)]
    todos: Vec<crate::todo::TodoItem>,
    #[serde(default)]
    completed_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    plan: CompletionPlan,
}

#[derive(Default, serde::Deserialize)]
struct CompletionPlan {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    future_work: Vec<crate::todo::FutureDirection>,
}

pub(crate) fn completed_at(msg: &DisplayMessage) -> Option<chrono::DateTime<chrono::Utc>> {
    if msg.title.as_deref() != Some("Todo completion") || !msg.content.contains("\"completed_at\"")
    {
        return None;
    }
    let snapshot: Snapshot = match serde_json::from_str(&msg.content) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            crate::logging::debug(&format!(
                "Could not decode todo completion timestamp: {error}"
            ));
            return None;
        }
    };
    if snapshot.todo_completion_version != 1 {
        return None;
    }
    snapshot.completed_at
}

pub(crate) fn format_time_ago_at(
    time: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    let duration = now.signed_duration_since(time);
    let seconds = duration.num_seconds().max(0);
    if seconds < 60 {
        return format!("{}s ago", seconds);
    }
    let minutes = duration.num_minutes();
    if minutes < 60 {
        return format!("{}m ago", minutes);
    }
    let hours = duration.num_hours();
    if hours < 24 {
        return format!("{}h ago", hours);
    }
    let days = duration.num_days();
    if days < 7 {
        return format!("{}d ago", days);
    }
    if days < 30 {
        return format!("{}w ago", days / 7);
    }
    format!("{}mo ago", days / 30)
}

pub(crate) fn next_age_change_delay(
    completed_at: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
) -> std::time::Duration {
    let secs = now.signed_duration_since(completed_at).num_seconds();
    if secs < 0 {
        return std::time::Duration::from_secs(1);
    }
    let next_secs = if secs < 60 {
        secs + 1
    } else if secs < 3600 {
        (secs / 60 + 1) * 60
    } else if secs < 86_400 {
        (secs / 3600 + 1) * 3600
    } else {
        (secs / 86_400 + 1) * 86_400
    };
    let next_at = completed_at + chrono::Duration::seconds(next_secs);
    next_at
        .signed_duration_since(now)
        .to_std()
        .unwrap_or(std::time::Duration::from_secs(1))
        .max(std::time::Duration::from_millis(50))
}

/// Update an already-rendered todo completion line's trailing `"  finished ..."`
/// span in place so cached transcript frames stay live without rebuilding the
/// body cache.
pub(crate) fn refresh_age_in_line(
    line: &mut Line<'static>,
    completed_at: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
    width: usize,
) -> bool {
    let Some(span) = line
        .spans
        .iter_mut()
        .rev()
        .find(|span| span.content.starts_with("  finished "))
    else {
        return false;
    };
    span.content = std::borrow::Cow::Owned(format!(
        "  finished {}",
        format_time_ago_at(completed_at, now)
    ));
    let alignment = line.alignment;
    let mut updated = super::super::truncate_line_with_ellipsis_to_width(line, width.max(1));
    updated.alignment = alignment;
    *line = updated;
    true
}

pub(super) fn render(
    msg: &DisplayMessage,
    width: u16,
    _diff_mode: crate::config::DiffDisplayMode,
) -> Option<Vec<Line<'static>>> {
    render_with_gate_diagnostics(
        msg,
        width,
        crate::config::config().features.todo_gate_diagnostics,
    )
}

fn render_with_gate_diagnostics(
    msg: &DisplayMessage,
    width: u16,
    show_gate_diagnostics: bool,
) -> Option<Vec<Line<'static>>> {
    if msg.title.as_deref() != Some("Todo completion") {
        return None;
    }
    // Legacy Markdown reports and unknown versions retain the normal system
    // renderer. Never fetch live state while rendering a historic message.
    let snapshot: Snapshot = match serde_json::from_str(&msg.content) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            crate::logging::debug(&format!(
                "Todo completion uses legacy text fallback: {error}"
            ));
            return None;
        }
    };
    if snapshot.todo_completion_version != 1 {
        return None;
    }
    let width = width.max(1) as usize;
    let mut lines =
        render_finished_todo_summary(&snapshot.todos, "", width, Some("Todo completion"));
    // Keep the age on the last lane row, below the optional plan heading.
    if let Some(completed_at) = snapshot.completed_at
        && let Some(last) = lines.last_mut()
    {
        let mut spans = last.spans.clone();
        spans.push(Span::styled(
            format!(
                "  finished {}",
                crate::tui::session_picker::format_time_ago(completed_at)
            ),
            Style::default().fg(todo_meta_color()),
        ));
        *last = super::super::truncate_line_with_ellipsis_to_width(&Line::from(spans), width);
    }
    if let Some(title) = snapshot.plan.title {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            lines.insert(
                0,
                super::super::truncate_line_with_ellipsis_to_width(
                    &Line::from(Span::styled(
                        title,
                        Style::default().fg(todo_group_color()).bold(),
                    )),
                    width,
                ),
            );
        }
    }
    todo_summary::push_future_directions(&mut lines, &snapshot.plan.future_work, "", width);
    if show_gate_diagnostics {
        lines.extend(render_gate_categories(&snapshot.observations, width));
    }
    Some(lines)
}

fn render_gate_categories(
    observations: &[crate::todo::GateObservation],
    width: usize,
) -> Vec<Line<'static>> {
    use crate::todo::GateObservationKind::*;
    if observations.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![super::super::truncate_line_with_ellipsis_to_width(
        &Line::from(Span::styled(
            "  Disabled gates that would have fired",
            Style::default().fg(todo_group_color()).bold(),
        )),
        width,
    )];
    for (kind, label) in [
        (IntentUnderstanding, "Intent understanding"),
        (ClosedFeedbackLoop, "Feedback loop closure"),
        (FeedbackLoopRelevance, "Feedback loop relevance"),
        (FeedbackLoopCoverage, "Feedback loop coverage"),
        (
            FeedbackLoopTraceability,
            "Requirement-to-check traceability",
        ),
    ] {
        if observations
            .iter()
            .any(|observation| observation.kind == kind)
        {
            lines.push(super::super::truncate_line_with_ellipsis_to_width(
                &Line::from(Span::styled(
                    format!("  • {label}"),
                    Style::default().fg(todo_warning_color()),
                )),
                width,
            ));
        }
    }
    lines
}

#[cfg(test)]
#[path = "todo_completion_tests.rs"]
mod tests;
