// Purpose: Parse /improve and /refactor arguments and build their launch, resume and stop prompts, notices and mode mappings.
// Invariants: Plan-only prompts forbid file edits and git changes, and extra words after status, resume or stop return the usage text instead of a command.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_improve/prompts.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// └── crates/jcode-tui/src/tui/app/runtime_types.rs
use super::*;

pub(in crate::tui::app) fn improve_usage() -> &'static str {
    "Usage: /improve [focus], /improve plan [focus], /improve resume, /improve status, or /improve stop"
}

pub(in crate::tui::app) fn parse_improve_command(
    trimmed: &str,
) -> Option<Result<ImproveCommand, String>> {
    let rest = trimmed.strip_prefix("/improve")?.trim();
    if rest.is_empty() {
        return Some(Ok(ImproveCommand::Run {
            plan_only: false,
            focus: None,
        }));
    }

    if rest == "status" {
        return Some(Ok(ImproveCommand::Status));
    }

    if rest == "resume" {
        return Some(Ok(ImproveCommand::Resume));
    }

    if rest == "stop" {
        return Some(Ok(ImproveCommand::Stop));
    }

    if rest == "plan" {
        return Some(Ok(ImproveCommand::Run {
            plan_only: true,
            focus: None,
        }));
    }

    if let Some(focus) = rest.strip_prefix("plan ") {
        let focus = focus.trim();
        return Some(if focus.is_empty() {
            Err(improve_usage().to_string())
        } else {
            Ok(ImproveCommand::Run {
                plan_only: true,
                focus: Some(focus.to_string()),
            })
        });
    }

    if rest.starts_with("status ") || rest.starts_with("resume ") || rest.starts_with("stop ") {
        return Some(Err(improve_usage().to_string()));
    }

    Some(Ok(ImproveCommand::Run {
        plan_only: false,
        focus: Some(rest.to_string()),
    }))
}

pub(in crate::tui::app) fn refactor_usage() -> &'static str {
    "Usage: /refactor [focus], /refactor plan [focus], /refactor resume, /refactor status, or /refactor stop"
}

pub(in crate::tui::app) fn parse_refactor_command(
    trimmed: &str,
) -> Option<Result<RefactorCommand, String>> {
    let rest = trimmed.strip_prefix("/refactor")?.trim();
    if rest.is_empty() {
        return Some(Ok(RefactorCommand::Run {
            plan_only: false,
            focus: None,
        }));
    }

    if rest == "status" {
        return Some(Ok(RefactorCommand::Status));
    }

    if rest == "resume" {
        return Some(Ok(RefactorCommand::Resume));
    }

    if rest == "stop" {
        return Some(Ok(RefactorCommand::Stop));
    }

    if rest == "plan" {
        return Some(Ok(RefactorCommand::Run {
            plan_only: true,
            focus: None,
        }));
    }

    if let Some(focus) = rest.strip_prefix("plan ") {
        let focus = focus.trim();
        return Some(if focus.is_empty() {
            Err(refactor_usage().to_string())
        } else {
            Ok(RefactorCommand::Run {
                plan_only: true,
                focus: Some(focus.to_string()),
            })
        });
    }

    if rest.starts_with("status ") || rest.starts_with("resume ") || rest.starts_with("stop ") {
        return Some(Err(refactor_usage().to_string()));
    }

    Some(Ok(RefactorCommand::Run {
        plan_only: false,
        focus: Some(rest.to_string()),
    }))
}

pub(in crate::tui::app) fn build_improve_prompt(plan_only: bool, focus: Option<&str>) -> String {
    let focus_line = focus
        .map(|focus| {
            format!(
                "\nFocus area: {}. Prefer this area when leverage is comparable, but you may choose a different task if it is clearly higher leverage.",
                focus.trim()
            )
        })
        .unwrap_or_default();

    if plan_only {
        format!(
            "You are entering improvement planning mode for this repository.\n\
Your job is to inspect the project and identify the highest-leverage improvements worth doing next.\n\
\n\
First inspect the codebase and current repo state. Then write a concise ranked todo list using `todo` with the best 3-7 candidate improvements. Prefer work that is high-impact, low-risk, and easy to validate. Consider refactors, reliability issues, missing tests, UX papercuts, docs gaps, startup/runtime performance, and profiling opportunities.\n\
\n\
This is plan-only mode: do not edit files, write patches, or otherwise modify source code or git state. Read/search/analyze freely, and you may run builds/tests/profiling commands if that helps you rank the work, but stop after presenting the todo list and brief rationale.\n\
\n\
Avoid broad speculative rewrites, cosmetic churn, and busywork. If the repo already has todos, replace them with a tighter ranked improve plan if appropriate.{}",
            focus_line,
        )
    } else {
        format!(
            "You are entering improvement mode for this repository.\n\
Your job is to identify and implement the highest-leverage safe improvements to this project, then reassess and continue only while further work is clearly worthwhile.\n\
\n\
First inspect the codebase and current repo state. Then write a concise ranked todo list using `todo` with the best 3-7 improvements to tackle next. Prefer work that is high-impact, low-risk, locally scoped, and easy to validate. Consider refactors, reliability issues, missing tests, UX papercuts, docs gaps, startup/runtime performance, and profiling opportunities.{}\n\
\n\
Execute the strongest items, updating the todo list as you go. Validate meaningful changes with builds, tests, or measurements. If you make performance claims, measure before and after when possible.\n\
\n\
After completing the batch, reassess. If strong opportunities remain, write a fresh todo list and continue. If remaining work has diminishing returns, stop and explain why the next ideas are not clearly worth the churn.\n\
\n\
Avoid broad speculative rewrites, cosmetic churn, and busywork. Do not invent work just to stay busy. If the repo already has todos, refine or replace them with the best current improve batch before continuing.",
            focus_line,
        )
    }
}

pub(in crate::tui::app) fn build_refactor_prompt(plan_only: bool, focus: Option<&str>) -> String {
    let focus_line = focus
        .map(|focus| {
            format!(
                "\nFocus area: {}. Prefer this area when leverage is comparable, but choose a different task if it is clearly higher leverage.",
                focus.trim()
            )
        })
        .unwrap_or_default();

    if plan_only {
        format!(
            "You are entering refactor planning mode for this repository.\n\
Your job is to inspect the project and identify the highest-leverage safe refactors worth doing next.\n\
\n\
First inspect the codebase, current repo state, and the in-repo quality docs if they exist, especially `docs/REFACTORING.md`, `docs/plans/CODE_QUALITY_10_10_PLAN.md`, and `docs/plans/CODE_QUALITY_TODO.md`. Then write a concise ranked todo list using `todo` with the best 3-7 candidate refactors. Prefer behavior-preserving extraction, file splits, dead-code deletion, warning reduction, test isolation, and clearer module boundaries.\n\
\n\
This is plan-only mode: do not edit files, write patches, or otherwise modify source code or git state. Read/search/analyze freely, and you may run builds/tests if that helps rank the work, but stop after presenting the ranked refactor plan and brief rationale.\n\
\n\
Avoid broad speculative rewrites, cosmetic churn, and risky busywork. If the repo already has todos, tighten or replace them with the best current refactor plan.{}",
            focus_line,
        )
    } else {
        format!(
            "You are entering refactor mode for this repository.\n\
Your job is to move the codebase closer to a practical 10/10 by making the highest-leverage safe refactors, validating them, getting an independent review, and only continuing while the next batch is clearly worth the churn.\n\
\n\
First inspect the codebase, current repo state, and the in-repo quality docs if they exist, especially `docs/REFACTORING.md`, `docs/plans/CODE_QUALITY_10_10_PLAN.md`, and `docs/plans/CODE_QUALITY_TODO.md`. Then write a concise ranked todo list using `todo` with the best 3-7 refactors to tackle next. Prefer behavior-preserving extraction, splitting oversized modules, dead-code deletion, warning reduction, test improvements, and boundary clarification.{}\n\
\n\
For v1, do the implementation work yourself in this main session. Do not create a swarm for ordinary execution. Keep changes locally scoped and easy to validate.\n\
\n\
After each meaningful batch, use the `swarm` tool with `action=spawn` exactly once to launch an independent read-only reviewer. In that worker prompt, explicitly forbid file edits, patch application, and git changes. Ask it to inspect the changed areas plus nearby tests and report concrete regressions, risks, abstraction problems, or follow-up refactors. Incorporate valid findings before continuing.\n\
\n\
Validate each meaningful batch with relevant builds, tests, or repo verification scripts. Prefer behavior-preserving changes first. After the batch and independent review, reassess. If strong refactors remain, write a fresh todo list and continue. If remaining work has diminishing returns or becomes too risky, stop and explain why.\n\
\n\
Avoid broad speculative rewrites, cosmetic churn, and busywork. Do not invent work just to stay busy.",
            focus_line,
        )
    }
}

pub(in crate::tui::app) fn improve_mode_for(plan_only: bool) -> ImproveMode {
    if plan_only {
        ImproveMode::ImprovePlan
    } else {
        ImproveMode::ImproveRun
    }
}

pub(in crate::tui::app) fn refactor_mode_for(plan_only: bool) -> ImproveMode {
    if plan_only {
        ImproveMode::RefactorPlan
    } else {
        ImproveMode::RefactorRun
    }
}

pub(in crate::tui::app) fn session_improve_mode_for(
    mode: ImproveMode,
) -> crate::session::SessionImproveMode {
    match mode {
        ImproveMode::ImproveRun => crate::session::SessionImproveMode::ImproveRun,
        ImproveMode::ImprovePlan => crate::session::SessionImproveMode::ImprovePlan,
        ImproveMode::RefactorRun => crate::session::SessionImproveMode::RefactorRun,
        ImproveMode::RefactorPlan => crate::session::SessionImproveMode::RefactorPlan,
    }
}

pub(in crate::tui::app) fn restore_improve_mode(
    mode: crate::session::SessionImproveMode,
) -> ImproveMode {
    match mode {
        crate::session::SessionImproveMode::ImproveRun => ImproveMode::ImproveRun,
        crate::session::SessionImproveMode::ImprovePlan => ImproveMode::ImprovePlan,
        crate::session::SessionImproveMode::RefactorRun => ImproveMode::RefactorRun,
        crate::session::SessionImproveMode::RefactorPlan => ImproveMode::RefactorPlan,
    }
}

pub(in crate::tui::app) fn improve_launch_notice(
    plan_only: bool,
    focus: Option<&str>,
    interrupted: bool,
) -> String {
    let action = if plan_only {
        "improvement plan"
    } else {
        "improvement loop"
    };
    let prefix = if interrupted {
        "👉 Interrupting and starting"
    } else {
        "🚀 Starting"
    };
    match focus.map(str::trim).filter(|focus| !focus.is_empty()) {
        Some(focus) => format!("{} {} focused on {}...", prefix, action, focus),
        None => format!("{} {}...", prefix, action),
    }
}

pub(in crate::tui::app) fn improve_stop_notice(interrupted: bool) -> String {
    if interrupted {
        "🛑 Interrupting and stopping the improve loop at the next safe point...".to_string()
    } else {
        "🛑 Stopping the improve loop after the next safe point...".to_string()
    }
}

pub(in crate::tui::app) fn improve_stop_prompt() -> String {
    "Stop improvement mode after the current safe point. Do not start a new improve batch. Update the todo list so it accurately reflects what is completed, cancelled, or still pending, and then summarize what remains plus why you stopped.".to_string()
}

pub(in crate::tui::app) fn refactor_launch_notice(
    plan_only: bool,
    focus: Option<&str>,
    interrupted: bool,
) -> String {
    let action = if plan_only {
        "refactor plan"
    } else {
        "refactor loop"
    };
    let prefix = if interrupted {
        "👉 Interrupting and starting"
    } else {
        "🚀 Starting"
    };
    match focus.map(str::trim).filter(|focus| !focus.is_empty()) {
        Some(focus) => format!("{} {} focused on {}...", prefix, action, focus),
        None => format!("{} {}...", prefix, action),
    }
}

pub(in crate::tui::app) fn refactor_stop_notice(interrupted: bool) -> String {
    if interrupted {
        "🛑 Interrupting and stopping the refactor loop at the next safe point...".to_string()
    } else {
        "🛑 Stopping the refactor loop after the next safe point...".to_string()
    }
}

pub(in crate::tui::app) fn refactor_stop_prompt() -> String {
    "Stop refactor mode after the current safe point. Do not start a new refactor batch. Update the todo list so it accurately reflects what is completed, cancelled, or still pending, note any remaining high-value refactors, and summarize why you stopped. If you finished a meaningful code batch without yet running the independent read-only review subagent, run that review before stopping.".to_string()
}

pub(in crate::tui::app) fn build_improve_resume_prompt(
    mode: ImproveMode,
    incomplete: &[&crate::todo::TodoItem],
) -> String {
    if incomplete.is_empty() {
        return match mode {
            ImproveMode::ImproveRun => "Resume improvement mode for this repository. Start by inspecting the current repo state, writing or refreshing a ranked todo list with `todo`, then continue implementing the highest-leverage safe improvements until the next ideas have diminishing returns.".to_string(),
            ImproveMode::ImprovePlan => "Resume improvement planning mode for this repository. Reinspect the current repo state, refresh the ranked improve todo list with `todo`, and stop after presenting the updated plan without editing files.".to_string(),
            ImproveMode::RefactorRun | ImproveMode::RefactorPlan => {
                "Resume improvement mode for this repository by first writing an improve-oriented todo list with `todo`, then continue only with high-leverage safe improvements.".to_string()
            }
        };
    }

    let mut todo_list = String::new();
    for todo in incomplete {
        let icon = if todo.status == "in_progress" {
            "🔄"
        } else {
            "⬜"
        };
        todo_list.push_str(&format!(
            "  {} [{}] {}\n",
            icon, todo.priority, todo.content
        ));
    }

    match mode {
        ImproveMode::ImproveRun => format!(
            "Resume improvement mode. Your current improve todo list still has {} incomplete item{}:\n\n{}\nContinue the highest-leverage work, keep the todo list accurate with `todo`, validate meaningful changes, and once this batch is done reassess whether another batch is still worth doing.",
            incomplete.len(),
            if incomplete.len() == 1 { "" } else { "s" },
            todo_list,
        ),
        ImproveMode::ImprovePlan => format!(
            "Resume improvement planning mode. The current improve todo list has {} pending item{}:\n\n{}\nRefresh or tighten this plan using `todo`, keeping it ranked and concrete, then stop without editing files.",
            incomplete.len(),
            if incomplete.len() == 1 { "" } else { "s" },
            todo_list,
        ),
        ImproveMode::RefactorRun | ImproveMode::RefactorPlan => format!(
            "Resume improvement mode with these incomplete items:\n\n{}\nContinue only the highest-leverage safe improvements and keep the todo list accurate with `todo`.",
            todo_list,
        ),
    }
}

pub(in crate::tui::app) fn build_refactor_resume_prompt(
    mode: ImproveMode,
    incomplete: &[&crate::todo::TodoItem],
) -> String {
    if incomplete.is_empty() {
        return match mode {
            ImproveMode::RefactorRun => "Resume refactor mode for this repository. Start by inspecting the current repo state and relevant quality docs, write or refresh a ranked refactor todo list with `todo`, implement the highest-leverage safe refactors yourself, validate them, run an independent read-only review subagent after each meaningful batch, and continue only while more work is clearly worth the churn.".to_string(),
            ImproveMode::RefactorPlan => "Resume refactor planning mode for this repository. Reinspect the current repo state and quality docs, refresh the ranked refactor todo list with `todo`, and stop after presenting the updated plan without editing files.".to_string(),
            ImproveMode::ImproveRun | ImproveMode::ImprovePlan => {
                "Resume refactor mode for this repository by first producing a ranked refactor todo list with `todo`, then continue only with high-leverage safe refactors.".to_string()
            }
        };
    }

    let mut todo_list = String::new();
    for todo in incomplete {
        let icon = if todo.status == "in_progress" {
            "🔄"
        } else {
            "⬜"
        };
        todo_list.push_str(&format!(
            "  {} [{}] {}\n",
            icon, todo.priority, todo.content
        ));
    }

    match mode {
        ImproveMode::RefactorRun => format!(
            "Resume refactor mode. Your current refactor todo list still has {} incomplete item{}:\n\n{}\nContinue the highest-leverage safe refactors yourself in this session, keep the todo list accurate with `todo`, validate meaningful changes, run one independent read-only review subagent after each meaningful batch, and then reassess whether another batch is still worth doing.",
            incomplete.len(),
            if incomplete.len() == 1 { "" } else { "s" },
            todo_list,
        ),
        ImproveMode::RefactorPlan => format!(
            "Resume refactor planning mode. The current refactor todo list has {} pending item{}:\n\n{}\nRefresh or tighten this plan using `todo`, keeping it ranked and concrete, then stop without editing files.",
            incomplete.len(),
            if incomplete.len() == 1 { "" } else { "s" },
            todo_list,
        ),
        ImproveMode::ImproveRun | ImproveMode::ImprovePlan => format!(
            "Resume refactor mode with these incomplete items:\n\n{}\nConvert them into the best current refactor batch, then continue only with high-leverage safe refactors.",
            todo_list,
        ),
    }
}
