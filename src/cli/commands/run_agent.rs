// Purpose: Run one prompt with an in-process agent, including todo follow-ups and background completions.
// Invariants: A provider failover offer is explained and never resent.
// Outbound module/file tree:
// src/cli/commands/run_agent.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/commands.rs
// ├── src/cli/commands/run_ndjson.rs
// ├── src/cli/commands/run_output.rs
// ├── src/cli/commands/todo_followup.rs
// └── src/cli/commands_json_output.rs
use anyhow::Result;

use super::json_output::RunUsage;
use super::run_ndjson::run_single_message_command_ndjson;
use super::run_output::{follow_up_output, run_report_provider_name};
use super::todo_followup::{RunFollowUps, run_command_auto_poke_max_turns};
use super::{RunCommandReport, RunPrompt};

pub(super) async fn run_single_message_with_agent(
    agent: &mut crate::agent::Agent,
    provider: std::sync::Arc<dyn crate::provider::Provider>,
    mut prompt: RunPrompt,
    emit_json: bool,
    emit_ndjson: bool,
) -> Result<()> {
    // A detached dependency can outlive a model turn without holding an
    // in-process activity guard. Keep this CLI continuation alive across the
    // wait too, rather than letting an idle-only runtime replacement lose it.
    // run_once's nested read reservations are deliberately safe.
    let completions = forward_background_completions(
        agent.session_id().to_string(),
        agent.soft_interrupt_queue(),
    );
    let result: Result<()> = async {
        let _runtime_activity = crate::runtime_activity::global().try_enter()?;
        crate::tool::client_approval::turn_starts(agent.session_id());
        if emit_ndjson && !emit_json {
            return run_single_message_command_ndjson(agent, provider, prompt).await;
        }
        let max_turns = run_command_auto_poke_max_turns();
        let mut follow_ups = RunFollowUps::default();
        let mut outputs = Vec::new();
        let run_start = agent.message_count();
        let mut next_message = std::mem::take(&mut prompt.message);
        let mut automatic = false;
        let auto_poke_stopped = loop {
            agent.start_auto_poke_tracking(
                automatic && crate::todo::is_auto_poke_message(&next_message),
            );
            automatic = true;
            let attachments = std::mem::take(&mut prompt.attachments);
            if emit_json {
                outputs.push(
                    agent
                        .run_once_capture_with_attachments(&next_message, attachments)
                        .await?,
                );
            } else {
                agent
                    .run_once_with_attachments(&next_message, attachments)
                    .await?;
            }
            if agent.auto_poke_stopped() {
                eprintln!("{}", crate::todo::TOOL_FREE_POKE_NOTICE);
                break Some(serde_json::json!({"type": "auto_poke_stopped",
                    "session_id": agent.session_id(), "reason": "no_tool_calls",
                    "message": crate::todo::TOOL_FREE_POKE_NOTICE}));
            }
            let Some(action) = follow_ups.after_turn(agent.session_id(), max_turns).await else {
                break None;
            };
            let (next, notice, event) = follow_up_output(action, agent.session_id(), &follow_ups);
            if let Some(notice) = notice {
                eprintln!("{notice}");
            }
            let Some(next) = next else { break Some(event) };
            next_message = next;
        };
        if emit_json {
            let report = RunCommandReport {
                session_id: agent.session_id().to_string(),
                provider: run_report_provider_name(
                    provider.as_ref(),
                    agent.session_provider_key().as_deref(),
                ),
                model: provider.model(),
                text: outputs.join("\n\n"),
                usage: agent.last_usage().clone(),
                auto_poke_stopped,
                run_usage: RunUsage::collect(agent, provider.as_ref(), run_start),
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Ok(())
    }
    .await;
    completions.abort();

    // `Agent::new` and session restore both register this process as the active
    // owner. Unlike the interactive lifecycle, `jcode run` has no later quit
    // path to close the session. Finalize after output has been emitted, while
    // returning the original command result unchanged. This prevents a normal
    // one-shot exit from looking like a stale-PID crash on the next startup
    // (issue #988).
    agent.mark_closed();
    result.map_err(explain_run_failover_prompt)
}

/// `jcode run` owns its agent in-process, so no daemon dispatches background
/// completions to it. Queue each waking completion for this session as a soft
/// interrupt; the turn loop injects it at its next safe point.
pub(super) fn forward_background_completions(
    session_id: String,
    queue: crate::agent::SoftInterruptQueue,
) -> tokio::task::JoinHandle<()> {
    let mut events = crate::bus::Bus::global().subscribe();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(crate::bus::BusEvent::BackgroundTaskCompleted(task))
                    if task.wake && task.session_id == session_id =>
                {
                    if let Ok(mut pending) = queue.lock() {
                        pending.push(crate::agent::SoftInterruptMessage {
                            content: crate::message::format_background_task_notification_markdown(
                                &task,
                            ),
                            images: Vec::new(),
                            urgent: false,
                            source: crate::agent::SoftInterruptSource::BackgroundTask,
                            client_id: None,
                        });
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => {}
            }
        }
    })
}

/// `jcode run` has no countdown and nobody to press Esc, so it never switches
/// provider on its own after a failover offer. Replace the machine-readable
/// prompt with plain words: what failed, what was not done, and how to use
/// the offered route. The command still fails (non-zero exit).
pub(super) fn explain_run_failover_prompt(error: anyhow::Error) -> anyhow::Error {
    let text = crate::util::format_error_chain(&error);
    let Some(prompt) = crate::provider::parse_failover_prompt_message(&text) else {
        return error;
    };
    anyhow::anyhow!(
        "{} is {}. jcode run did not resend the prompt anywhere else. {} serves the same model: rerun with --model {} to use it.",
        prompt.from_label,
        prompt.reason,
        prompt.to_label,
        prompt.to_provider
    )
}

pub(super) fn restore_agent_session_if_requested(
    agent: &mut crate::agent::Agent,
    resume_session: Option<&str>,
) -> Result<()> {
    if let Some(session_id) = resume_session {
        agent.restore_session(session_id)?;
    }
    Ok(())
}
