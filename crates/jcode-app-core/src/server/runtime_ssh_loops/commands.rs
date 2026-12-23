// Purpose: Handle workflow start, resume, stop, status and recovery actions for remote sessions.
// Invariants: Allow control while busy without dispatching a second turn and only emit validated server-generated prompts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/interruption.rs
// └── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/workflow.rs
use super::*;

pub(in crate::server) fn handles(command: &str) -> bool {
    matches!(command, "poke" | "improve" | "refactor" | "fix")
}

fn status_data(session_id: &str, state: &LoopState) -> Result<Value> {
    let todos = todo::load_todos(session_id)?;
    Ok(
        json!({"session_id": session_id, "poke_enabled": state.poke_enabled,
        "workflow": state.workflow, "turns": state.turns, "last_notice": state.last_notice,
        "todos": todos, "server_owned": true}),
    )
}

fn status_result(session_id: &str, state: &LoopState) -> Result<(Value, String)> {
    let data = status_data(session_id, state)?;
    Ok((data.clone(), serde_json::to_string_pretty(&data)?))
}

fn is_poke_restart(args: &[String]) -> bool {
    args.is_empty() || matches!(args, [action] if matches!(action.as_str(), "continue" | "resume"))
}

/// A busy session can arm continuation, but must not dispatch a second turn.
pub(in crate::server) fn control_for_turn(
    session_id: &str,
    command: &str,
    args: &[String],
    busy: bool,
) -> Result<Option<(Value, String)>> {
    if busy && command == "poke" && is_poke_restart(args) {
        return control(session_id, command, &["on".into()]);
    }
    control(session_id, command, args)
}

/// Status and stop do not need the Agent mutex. A user can disarm a loop while
/// its current model/tool turn is running. Stopping never cancels unrelated work.
pub(in crate::server) fn control(
    session_id: &str,
    command: &str,
    args: &[String],
) -> Result<Option<(Value, String)>> {
    if !matches!(command, "poke" | "improve" | "refactor") {
        return Ok(None);
    }
    let [action] = args else {
        return Ok(None);
    };
    if action == "status" {
        let _lock = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        return status_result(session_id, &read_state(&state_path(session_id)?)?).map(Some);
    }
    if command == "poke" && action == "on" {
        return update_state(session_id, |state| {
            state.rearm_on_user_turn = false;
            state.user_prompt_since_pause = false;
            state.paused_at_unix_secs = None;
            state.paused_todo_fingerprint = None;
            if !state.poke_enabled {
                state.poke_enabled = true;
                state.policy = todo::followup::FollowUpPolicy::new(true);
            }
            if let Some(workflow) = state.workflow.as_mut() {
                workflow.active = true;
            }
            let message =
                "Daemon auto-poke enabled. Continuation will be checked at the next turn boundary."
                    .to_string();
            state.last_notice = Some(message.clone());
            let data = status_data(session_id, state)?;
            Ok(Some((data, message)))
        });
    }
    if command == "poke" && action == "pause" {
        return update_state(session_id, |state| {
            if state.poke_enabled {
                state.rearm_on_user_turn = true;
                state.user_prompt_since_pause = false;
                state.paused_at_unix_secs = Some(now_unix_secs());
                state.paused_todo_fingerprint = todo_fingerprint(session_id);
            }
            state.poke_enabled = false;
            if let Some(workflow) = state.workflow.as_mut() {
                workflow.active = false;
            }
            state.policy.disable();
            let message =
                "Paused /poke until your next message. The current turn is not cancelled."
                    .to_string();
            state.last_notice = Some(message.clone());
            let data = status_data(session_id, state)?;
            Ok(Some((data, message)))
        });
    }
    if !matches!(action.as_str(), "off" | "stop") {
        return Ok(None);
    }
    update_state(session_id, |state| {
        if command == "poke" {
            state.poke_enabled = false;
            state.rearm_on_user_turn = false;
            state.user_prompt_since_pause = false;
            state.paused_at_unix_secs = None;
            state.paused_todo_fingerprint = None;
            if let Some(workflow) = state.workflow.as_mut() {
                workflow.active = false;
            }
        } else if let Some(workflow) = state.workflow.as_mut().filter(|w| w.kind == command) {
            workflow.active = false;
        } else {
            return status_result(session_id, state).map(Some);
        }
        // Workflow stop disarms its own continuation. Explicit poke mode can
        // still continue independent todos only when no workflow owns them.
        state.policy.disable();
        state.last_notice = Some(format!(
            "Stopped /{command} at the next turn boundary. The current turn is not cancelled."
        ));
        let data = status_data(session_id, state)?;
        Ok(Some((
            data,
            state.last_notice.as_deref().unwrap_or("").to_owned(),
        )))
    })
}

pub(super) fn launch_prompt(workflow: &Workflow, resume: bool) -> String {
    let aim = if workflow.kind == "refactor" {
        "behavior-preserving refactors, module boundaries, dead code and test isolation"
    } else {
        "high-leverage reliability, UX, tests and measurable performance improvements"
    };
    let focus = workflow
        .focus
        .as_deref()
        .unwrap_or("the repository's highest-leverage safe opportunities");
    let execution = if workflow.plan_only {
        "Plan only. Do not edit files, apply patches, or change git state. Stop after a ranked plan and rationale."
    } else {
        "Implement the strongest safe items and validate meaningful changes. Reassess after each batch. Stop at diminishing returns, do not invent busywork or perform speculative rewrites."
    };
    let review = if workflow.kind == "refactor" && !workflow.plan_only {
        " After a meaningful batch, get one independent read-only review, explicitly forbidding edits or git changes, then address valid findings."
    } else {
        ""
    };
    format!(
        "{} server-owned {} workflow in this session. Inspect the current code and git state. Focus: {focus}. Prioritize {aim}. Read existing todos before updating them into a ranked, scoped plan of 3-7 worthwhile items. {execution}{review} Preserve unrelated work and accurately maintain the todo state.",
        if resume {
            "Resume the persisted"
        } else {
            "Start a"
        },
        workflow.kind
    )
}

/// Structured execution, never arbitrary slash-prompt fallthrough. next_prompt
/// is a server-generated work item that the runtime dispatcher launches on the
/// remote Agent using its normal turn lifecycle after dropping the Agent lock.
pub(in crate::server) async fn execute(
    agent: &mut Agent,
    command: &str,
    args: &[String],
) -> Result<(Value, String)> {
    let session_id = agent.session_id().to_string();
    if let Some(result) = control(&session_id, command, args)? {
        return Ok(result);
    }
    if command == "fix" {
        if !args.is_empty() {
            bail!("Usage: /fix");
        }
        // The client connection is not threaded here; the recovery routine is the caller.
        let data = agent.recover_runtime_context(
            &crate::server::client_actions::daemon_compact_context("server:runtime_recovery"),
        )?;
        let message = format!(
            "Recovered remote runtime context in session `{session_id}` without clearing history. Repaired {} missing tool outputs and reset provider resume/cache state. {}",
            data["repaired_tool_outputs"],
            data["compaction_message"].as_str().unwrap_or("")
        );
        return Ok((data, message));
    }
    if command == "poke" {
        if !is_poke_restart(args) {
            bail!("Usage: /poke [on|off|status|continue]");
        }
        return update_state(&session_id, |state| {
            state.poke_enabled = true;
            // /poke is an explicit restart, not an implicit budget reset after
            // every model turn. Circuit breakers survive ordinary turns/reload.
            state.policy = todo::followup::FollowUpPolicy::new(true);
            state.last_notice = None;
            if let Some(workflow) = state.workflow.as_mut() {
                workflow.active = true;
            }
            let snapshot = snapshot(&session_id)?;
            let decision = state.policy.decide(&snapshot);
            apply_effects(&session_id, &decision.effects)?;
            let next_prompt = decision.follow_up.as_ref().map(|f| f.message.clone());
            state.last_notice = decision.follow_up.map(|f| f.notice).or(decision.notice);
            let mut data = status_data(&session_id, state)?;
            if let Some(prompt) = next_prompt {
                data["next_prompt"] = json!(prompt);
            }
            let message = state.last_notice.clone().unwrap_or_else(|| {
                "Remote poke enabled. No actionable todo continuation is needed.".into()
            });
            Ok((data, message))
        });
    }
    if !matches!(command, "improve" | "refactor") {
        bail!("Unsupported remote loop command: {command}");
    }
    let resume = args
        .first()
        .is_some_and(|a| matches!(a.as_str(), "resume" | "continue"));
    if args.len() > 1
        && args.first().is_some_and(|a| {
            matches!(
                a.as_str(),
                "status" | "stop" | "off" | "resume" | "continue"
            )
        })
    {
        bail!("Usage: /{command} [focus|plan [focus]|resume|status|stop]");
    }
    update_state(&session_id, |state| {
        if resume {
            let workflow = state
                .workflow
                .as_mut()
                .filter(|w| w.kind == command)
                .context("No persisted workflow of this kind to resume. Start one first.")?;
            workflow.active = true;
        } else {
            let plan_only = args.first().is_some_and(|a| a == "plan");
            let focus_args = if plan_only { &args[1..] } else { args };
            let focus = (!focus_args.is_empty()).then(|| focus_args.join(" "));
            state.workflow = Some(Workflow {
                kind: command.into(),
                plan_only,
                focus,
                active: true,
            });
        }
        let workflow = state
            .workflow
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Workflow was not initialized"))?;
        state.policy = todo::followup::FollowUpPolicy::new(!workflow.plan_only);
        let prompt = launch_prompt(workflow, resume);
        state.last_notice = Some(format!(
            "{} remote /{command}{} workflow.",
            if resume { "Resumed" } else { "Started" },
            if workflow.plan_only { " planning" } else { "" }
        ));
        let mut data = status_data(&session_id, state)?;
        data["next_prompt"] = json!(prompt);
        Ok((data, state.last_notice.as_deref().unwrap_or("").to_owned()))
    })
}
