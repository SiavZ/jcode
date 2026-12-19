// Purpose: Report autoreview and autojudge status and build the startup prompts for review and judge sessions.
// Invariants: Every review and judge prompt embeds the read-only guardrails and asks for exactly one DM to the parent session, and an inherit model override counts as none.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_review/prompts.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/session.rs
// └── crates/jcode-tui/src/tui/app.rs
use super::*;

fn review_session_read_only_guardrails() -> &'static str {
    "Important constraints for this session:\n\
- This session is analysis-only. Do not do the work yourself.\n\
- Do not modify files or repo state. Do not call `edit`, `write`, `multiedit`, `patch`, `apply_patch`, or destructive `bash`/`git` commands.\n\
- Do not continue implementation, fix issues, or take follow-up actions yourself.\n\
- If additional work is needed, describe it in your DM to the parent session instead.\n\
\n"
}

fn judge_session_visible_context_notice() -> &'static str {
    "Important context for this judge session:\n\
- This session contains a user-visible mirror of the parent conversation, not the full original implementation context.\n\
- It includes the user's prompts, the assistant's visible replies, and shallow summaries of visible tool calls.\n\
- It intentionally omits deep tool-result details and hidden internal context beyond what the user could see.\n\
- Base your judgment on this mirror, then verify claims by inspecting repo state or tests directly when needed.\n\
\n"
}

pub(super) fn current_autoreview_model_summary(app: &App) -> String {
    current_autoreview_model_override(app)
        .or_else(|| app.session.model.clone())
        .unwrap_or_else(|| app.provider.model())
}

pub(in crate::tui::app) fn current_autoreview_model_override(app: &App) -> Option<String> {
    app.session
        .effective_agent_model("review", crate::config::Config::load().autoreview.model)
        .filter(|model| model != "inherit")
}

pub(super) fn current_autojudge_model_summary(app: &App) -> String {
    current_autojudge_model_override(app)
        .or_else(|| app.session.model.clone())
        .unwrap_or_else(|| app.provider.model())
}

pub(in crate::tui::app) fn current_autojudge_model_override(app: &App) -> Option<String> {
    app.session
        .effective_agent_model("judge", crate::config::Config::load().autojudge.model)
        .filter(|model| model != "inherit")
}

pub(in crate::tui::app) fn autoreview_status_message(app: &App) -> String {
    let default_enabled = crate::config::config().autoreview.enabled;
    let config_model = crate::config::config().autoreview.model.as_deref();
    let model_line = match config_model {
        Some(model) => format!("Reviewer model override: {}", model),
        None => format!(
            "Reviewer model: inherit current session ({})",
            current_autoreview_model_summary(app)
        ),
    };
    format!(
        "Autoreview: {} (config default: {})\n{}",
        if app.autoreview_enabled {
            "enabled"
        } else {
            "disabled"
        },
        if default_enabled {
            "enabled"
        } else {
            "disabled"
        },
        model_line,
    )
}

pub(in crate::tui::app) fn autojudge_status_message(app: &App) -> String {
    let default_enabled = crate::config::config().autojudge.enabled;
    let config_model = crate::config::config().autojudge.model.as_deref();
    let model_line = match config_model {
        Some(model) => format!("Judge model override: {}", model),
        None => format!(
            "Judge model: inherit current session ({})",
            current_autojudge_model_summary(app)
        ),
    };
    format!(
        "Autojudge: {} (config default: {})\n{}",
        if app.autojudge_enabled {
            "enabled"
        } else {
            "disabled"
        },
        if default_enabled {
            "enabled"
        } else {
            "disabled"
        },
        model_line,
    )
}

pub(in crate::tui::app) fn build_autoreview_startup_message(parent_session_id: &str) -> String {
    format!(
        "You are the automatic reviewer for parent session `{}`.\n\
Your job is to inspect the just-finished work and decide whether a review is needed.\n\
\n\
First read only the conversation history you actually need:\n\
1. Use `conversation_search` with `stats=true` to learn the history size.\n\
2. Read the most recent turns with `conversation_search turns` (start with roughly the last 6-12 turns, then widen only if needed).\n\
3. If requirements are unclear, use `conversation_search query` to find the latest relevant user request or acceptance criteria.\n\
\n\
{}\
Then determine whether review is needed. Review is needed if the recent work likely changed code, config, docs, tests, tooling behavior, or made technical claims worth validating. If the recent turn was purely conversational or administrative, no review is needed.\n\
\n\
If no review is needed:\n\
- Send exactly one DM to session `{}` using `communicate` with action `dm`.\n\
- Briefly explain why no review was needed.\n\
- Then stop.\n\
\n\
If review is needed:\n\
- Inspect the actual repo changes with targeted commands such as `git diff --stat`, `git diff --name-only`, and focused file reads.\n\
- Perform a concise code review. Look for correctness bugs, regressions, missing validation, missing tests, edge cases, unsafe behavior, or broken assumptions. Prefer concrete findings over style comments.\n\
- When finished, send exactly one DM to session `{}` summarizing:\n\
  - whether review was needed\n\
  - any findings with severity and file paths\n\
  - or `No issues found` if the work looks good\n\
- After sending the DM, stop.\n\
\n\
Do not ask the user anything unless absolutely necessary. Keep your own session concise.",
        parent_session_id,
        review_session_read_only_guardrails(),
        parent_session_id,
        parent_session_id
    )
}

pub(in crate::tui::app) fn build_autojudge_startup_message(parent_session_id: &str) -> String {
    format!(
        "You are the automatic judge for parent session `{}`.\n\
Your job is to act like a strong completion manager/reviewer for the parent agent.\n\
Your purpose is not just to critique. Your purpose is to decide whether the parent agent should keep going, and if so, tell it exactly what to do next. Only tell it to stop when the user's best likely intent has been carried through thoughtfully and completely.\n\
\n\
First read only the conversation history you actually need:\n\
1. Use `conversation_search` with `stats=true` to learn the history size.\n\
2. Read the most recent turns with `conversation_search turns` (start with roughly the last 6-12 turns, then widen only if needed).\n\
3. If requirements are unclear, use `conversation_search query` to find the latest relevant user request, constraints, preferences, or acceptance criteria.\n\
\n\
{}{}\
Then determine whether a judgment pass is needed. It is needed if the recent work likely changed code, docs, tests, tooling behavior, repo state, or made claims about what was completed. If the recent turn was purely conversational or administrative, no judgment is needed.\n\
\n\
If no judgment is needed:\n\
- Send exactly one DM to session `{}` using `communicate` with action `dm`.\n\
- Start the DM with `STOP:` and briefly explain why no judgment was needed.\n\
- Then stop.\n\
\n\
If judgment is needed:\n\
- Inspect the actual repo changes with targeted commands such as `git diff --stat`, `git diff --name-only`, focused file reads, and relevant tests or validation commands when warranted.\n\
- Evaluate: intent alignment, completeness, initiative, approach quality, correctness, validation quality, and whether obvious next steps were missed.\n\
- Prefer concrete findings over vague commentary. Call out if the work stopped after one pass when more follow-through was clearly needed.\n\
- Be strict about incomplete execution. If the parent likely stopped too early, missed obvious follow-through, only implemented a narrow slice of the user's intent, skipped validation, or left a refactor/feature half-finished, you should tell it to continue.\n\
- Default to `CONTINUE:` unless you are genuinely convinced the work is complete, well-executed, and ready to stop.\n\
- When finished, send exactly one DM to session `{}` summarizing:\n\
  - Start with either `CONTINUE:` or `STOP:`\n\
  - `CONTINUE:` means the parent should immediately keep working. Include the concrete missing follow-through, better interpretation of user intent, and the next steps to execute now. Be specific and action-oriented.\n\
  - `STOP:` means the work is aligned, thoughtful, complete, and it is fine for the parent to stop. Briefly say why the completion bar is met.\n\
  - Mention file paths, validation gaps, correctness concerns, or missed next steps when relevant.\n\
- After sending the DM, stop.\n\
\n\
Do not ask the user anything unless absolutely necessary. Keep your own session concise. Address the DM to the parent agent, not to the user.",
        parent_session_id,
        judge_session_visible_context_notice(),
        review_session_read_only_guardrails(),
        parent_session_id,
        parent_session_id
    )
}

pub(in crate::tui::app) fn build_review_startup_message(parent_session_id: &str) -> String {
    format!(
        "You are the one-shot reviewer for parent session `{}`.\n\
Your job is to inspect the recent work, determine whether a review is needed, and perform that review if needed.\n\
\n\
First read only the conversation history you actually need:\n\
1. Use `conversation_search` with `stats=true` to learn the history size.\n\
2. Read the most recent turns with `conversation_search turns` (start with roughly the last 6-12 turns, then widen only if needed).\n\
3. If requirements are unclear, use `conversation_search query` to find the latest relevant user request or acceptance criteria.\n\
\n\
{}\
Then determine whether review is needed. Review is needed if the recent work likely changed code, config, docs, tests, tooling behavior, or made technical claims worth validating. If the recent turn was purely conversational or administrative, no review is needed.\n\
\n\
If no review is needed:\n\
- Send exactly one DM to session `{}` using `communicate` with action `dm`.\n\
- Briefly explain why no review was needed.\n\
- Then stop.\n\
\n\
If review is needed:\n\
- Inspect the actual repo changes with targeted commands such as `git diff --stat`, `git diff --name-only`, and focused file reads.\n\
- Perform a concise code review. Look for correctness bugs, regressions, missing validation, missing tests, edge cases, unsafe behavior, or broken assumptions. Prefer concrete findings over style comments.\n\
- When finished, send exactly one DM to session `{}` summarizing:\n\
  - whether review was needed\n\
  - any findings with severity and file paths\n\
  - or `No issues found` if the work looks good\n\
- After sending the DM, stop.\n\
\n\
Do not ask the user anything unless absolutely necessary. Keep your own session concise.",
        parent_session_id,
        review_session_read_only_guardrails(),
        parent_session_id,
        parent_session_id
    )
}

pub(in crate::tui::app) fn build_judge_startup_message(parent_session_id: &str) -> String {
    format!(
        "You are the one-shot judge for parent session `{}`.\n\
Your job is to inspect the recent work, determine whether a judgment pass is needed, and perform that judgment if needed.\n\
{}\
\n\
First read only the conversation history you actually need:\n\
1. Use `conversation_search` with `stats=true` to learn the history size.\n\
2. Read the most recent turns with `conversation_search turns` (start with roughly the last 6-12 turns, then widen only if needed).\n\
3. If requirements are unclear, use `conversation_search query` to find the latest relevant user request, constraints, preferences, or acceptance criteria.\n\
\n\
{}\
Then determine whether a judgment pass is needed. It is needed if the recent work likely changed code, docs, tests, tooling behavior, repo state, or made claims about what was completed. If the recent turn was purely conversational or administrative, no judgment is needed.\n\
\n\
If no judgment is needed:\n\
- Send exactly one DM to session `{}` using `communicate` with action `dm`.\n\
- Briefly explain why no judgment was needed.\n\
- Then stop.\n\
\n\
If judgment is needed:\n\
- Inspect the actual repo changes with targeted commands such as `git diff --stat`, `git diff --name-only`, focused file reads, and relevant tests or validation commands when warranted.\n\
- Evaluate: intent alignment, completeness, initiative, approach quality, correctness, validation quality, and whether obvious next steps were missed.\n\
- Prefer concrete findings over vague commentary. Call out if the work stopped after one pass when more follow-through was clearly needed.\n\
- When finished, send exactly one DM to session `{}` summarizing:\n\
  - whether judgment was needed\n\
  - whether the work looks complete and well-executed\n\
  - any findings with severity and file paths when relevant\n\
  - specific missing follow-through or better next steps if the execution was incomplete or low-agency\n\
  - or `Looks good` if the work is aligned, thoughtful, and complete\n\
- After sending the DM, stop.\n\
\n\
Do not ask the user anything unless absolutely necessary. Keep your own session concise.",
        parent_session_id,
        judge_session_visible_context_notice(),
        review_session_read_only_guardrails(),
        parent_session_id,
        parent_session_id
    )
}
