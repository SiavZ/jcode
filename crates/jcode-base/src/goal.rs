// Purpose: Display goal overviews, detail pages and badges and attach the displayed goal to the session.
// Invariants: Respect explicit focus choices and avoid stealing focus from unrelated pages on subsequent automatic updates.
// Outbound module/file tree:
// crates/jcode-base/src/goal.rs
// ├── crates/jcode-base/src/goal/store.rs
// ├── crates/jcode-base/src/goal_tests.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-task-types/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/goal.rs
// ├── crates/jcode-app-core/src/tool/goal.rs
// ├── crates/jcode-app-core/src/tool/goal_tests.rs
// ├── crates/jcode-base/src/goal_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/commands/goals.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_session.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
use anyhow::Result;
use std::path::Path;

mod store;
pub use jcode_task_types::{Goal, GoalMilestone, GoalScope, GoalStatus, GoalStep, GoalUpdate};
pub use store::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalDisplayMode {
    Auto,
    Focus,
    UpdateOnly,
    None,
}

impl GoalDisplayMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "focus" => Some(Self::Focus),
            "update_only" => Some(Self::UpdateOnly),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GoalDisplayResult {
    pub goal: Goal,
    pub snapshot: crate::side_panel::SidePanelSnapshot,
}

pub fn open_goals_overview_for_session(
    session_id: &str,
    working_dir: Option<&Path>,
    focus: bool,
) -> Result<crate::side_panel::SidePanelSnapshot> {
    let goals = list_relevant_goals(working_dir)?;
    crate::side_panel::write_markdown_page(
        session_id,
        "goals",
        Some("Goals"),
        &render_goals_overview(&goals),
        focus,
    )
}

pub fn refresh_goals_overview_for_session(
    session_id: &str,
    working_dir: Option<&Path>,
) -> Result<Option<crate::side_panel::SidePanelSnapshot>> {
    let snapshot = crate::side_panel::snapshot_for_session(session_id)?;
    if !snapshot.pages.iter().any(|page| page.id == "goals") {
        return Ok(None);
    }

    let focus = snapshot.focused_page_id.as_deref() == Some("goals");
    Ok(Some(open_goals_overview_for_session(
        session_id,
        working_dir,
        focus,
    )?))
}

pub fn open_goal_for_session(
    session_id: &str,
    working_dir: Option<&Path>,
    id: &str,
    explicit_focus: bool,
) -> Result<Option<GoalDisplayResult>> {
    let Some(goal) = load_goal(id, None, working_dir)? else {
        return Ok(None);
    };
    let snapshot = write_goal_page(
        session_id,
        working_dir,
        &goal,
        if explicit_focus {
            GoalDisplayMode::Focus
        } else {
            GoalDisplayMode::Auto
        },
    )?;
    Ok(Some(GoalDisplayResult { goal, snapshot }))
}

pub fn resume_goal_for_session(
    session_id: &str,
    working_dir: Option<&Path>,
    explicit_focus: bool,
) -> Result<Option<GoalDisplayResult>> {
    let Some(goal) = resume_goal(session_id, working_dir)? else {
        return Ok(None);
    };
    let snapshot = write_goal_page(
        session_id,
        working_dir,
        &goal,
        if explicit_focus {
            GoalDisplayMode::Focus
        } else {
            GoalDisplayMode::Auto
        },
    )?;
    Ok(Some(GoalDisplayResult { goal, snapshot }))
}

pub fn write_goal_page(
    session_id: &str,
    working_dir: Option<&Path>,
    goal: &Goal,
    display: GoalDisplayMode,
) -> Result<crate::side_panel::SidePanelSnapshot> {
    let page_id = goal_page_id(&goal.id);
    let page_title = format!("Goal: {}", goal.title);
    let focus = match display {
        GoalDisplayMode::None => false,
        GoalDisplayMode::Focus => true,
        GoalDisplayMode::UpdateOnly => false,
        GoalDisplayMode::Auto => should_focus_goal_page(session_id, &page_id)?,
    };
    let snapshot = crate::side_panel::write_markdown_page(
        session_id,
        &page_id,
        Some(&page_title),
        &render_goal_detail(goal),
        focus,
    )?;
    attach_goal_to_session(session_id, goal, working_dir)?;
    Ok(snapshot)
}

pub fn goal_page_id(id: &str) -> String {
    format!("goal.{}", jcode_task_types::sanitize_goal_id(id))
}

pub fn header_badge(
    working_dir: Option<&Path>,
    snapshot: &crate::side_panel::SidePanelSnapshot,
) -> Option<String> {
    if let Some(page) = snapshot.focused_page()
        && page.id.starts_with("goal.")
    {
        return Some(format!("🎯 {}*", truncate_title(&page.title, 28)));
    }

    let goals = list_relevant_goals(working_dir).ok()?;
    let active: Vec<_> = goals
        .into_iter()
        .filter(|goal| {
            matches!(
                goal.status,
                GoalStatus::Active | GoalStatus::Blocked | GoalStatus::Draft
            )
        })
        .collect();
    match active.as_slice() {
        [] => None,
        [goal] => Some(format!("🎯 {}", truncate_title(&goal.title, 28))),
        many => Some(format!("🎯 {} active", many.len())),
    }
}

pub fn render_goals_overview(goals: &[Goal]) -> String {
    let mut out = String::from("# Goals\n\n");
    if goals.is_empty() {
        out.push_str(
            "No goals yet. Use the `goal` tool or `/goals show <id>` after creating one.\n",
        );
        return out;
    }

    for goal in goals {
        out.push_str(&format!(
            "## {}\n- Status: {}\n- Scope: {}\n",
            goal.title,
            goal.status.as_str(),
            goal.scope.as_str()
        ));
        if let Some(progress) = goal.progress_percent {
            out.push_str(&format!("- Progress: {}%\n", progress));
        }
        if let Some(milestone) = goal.current_milestone() {
            out.push_str(&format!("- Current milestone: {}\n", milestone.title));
        }
        if let Some(next_step) = goal.next_steps.first() {
            out.push_str(&format!("- Next step: {}\n", next_step));
        }
        out.push_str(&format!("- Id: `{}`\n\n", goal.id));
    }
    out
}

pub fn render_goal_detail(goal: &Goal) -> String {
    let mut out = format!(
        "# Goal: {}\n\n**Status:** {}  \n**Scope:** {}  \n**Updated:** {}  \n",
        goal.title,
        goal.status.as_str(),
        goal.scope.as_str(),
        goal.updated_at.format("%Y-%m-%d %H:%M")
    );
    if let Some(progress) = goal.progress_percent {
        out.push_str(&format!("**Progress:** {}%  \n", progress));
    }
    out.push('\n');

    if !goal.description.trim().is_empty() {
        out.push_str("## Description\n");
        out.push_str(goal.description.trim());
        out.push_str("\n\n");
    }
    if !goal.why.trim().is_empty() {
        out.push_str("## Why\n");
        out.push_str(goal.why.trim());
        out.push_str("\n\n");
    }
    if !goal.success_criteria.is_empty() {
        out.push_str("## Success criteria\n");
        for item in &goal.success_criteria {
            out.push_str(&format!("- {}\n", item));
        }
        out.push('\n');
    }
    if let Some(milestone) = goal.current_milestone() {
        out.push_str(&format!("## Current milestone\n### {}\n", milestone.title));
        if milestone.steps.is_empty() {
            out.push_str(&format!("- Status: {}\n\n", milestone.status));
        } else {
            for step in &milestone.steps {
                let checked = if step.status == "completed" { "x" } else { " " };
                out.push_str(&format!("- [{}] {}\n", checked, step.content));
            }
            out.push('\n');
        }
    }
    if !goal.milestones.is_empty() {
        out.push_str("## Milestones\n");
        for milestone in &goal.milestones {
            let marker = if goal.current_milestone_id.as_deref() == Some(milestone.id.as_str()) {
                "→"
            } else {
                "-"
            };
            out.push_str(&format!(
                "{} {} ({})\n",
                marker, milestone.title, milestone.status
            ));
        }
        out.push('\n');
    }
    if !goal.next_steps.is_empty() {
        out.push_str("## Next steps\n");
        for (idx, step) in goal.next_steps.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", idx + 1, step));
        }
        out.push('\n');
    }
    if !goal.blockers.is_empty() {
        out.push_str("## Blockers\n");
        for blocker in &goal.blockers {
            out.push_str(&format!("- {}\n", blocker));
        }
        out.push('\n');
    }
    if !goal.updates.is_empty() {
        out.push_str("## Recent updates\n");
        for update in goal.updates.iter().rev().take(8) {
            out.push_str(&format!(
                "- {}: {}\n",
                update.at.format("%Y-%m-%d"),
                update.summary
            ));
        }
    }
    out
}

fn should_focus_goal_page(session_id: &str, page_id: &str) -> Result<bool> {
    let snapshot = crate::side_panel::snapshot_for_session(session_id)?;
    let has_goal_page = snapshot
        .pages
        .iter()
        .any(|page| page.id == "goals" || page.id.starts_with("goal."));
    let focused = snapshot.focused_page_id.as_deref();
    Ok(!has_goal_page || focused == Some(page_id) || focused == Some("goals"))
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    let raw = title.trim_start_matches("Goal: ").trim();
    let char_count = raw.chars().count();
    if char_count <= max_chars {
        raw.to_string()
    } else if max_chars <= 1 {
        "…".to_string()
    } else {
        let clipped: String = raw.chars().take(max_chars - 1).collect();
        format!("{}…", clipped)
    }
}

#[cfg(test)]
#[path = "goal_tests.rs"]
mod goal_tests;
