// Purpose: Run one prompt and stream its events as NDJSON.
// Invariants: Every event is one JSON line. An error is emitted before the command fails.
// Outbound module/file tree:
// src/cli/commands/run_ndjson.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/commands.rs
// ├── src/cli/commands/run_output.rs
// ├── src/cli/commands/todo_followup.rs
// └── src/cli/commands_json_output.rs
use anyhow::Result;

use super::json_output::{RunUsage, emit_ndjson_event, write_json_line};
use super::run_output::{follow_up_output, run_report_provider_name};
use super::todo_followup::{RunFollowUps, run_command_auto_poke_max_turns};
use super::{NdjsonRunState, RunCommandReport, RunPrompt};

pub(super) async fn run_single_message_command_ndjson(
    agent: &mut crate::agent::Agent,
    provider: std::sync::Arc<dyn crate::provider::Provider>,
    mut prompt: RunPrompt,
) -> Result<()> {
    let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
    let run_start = agent.message_count();
    let session_id = agent.session_id().to_string();
    let provider_name =
        run_report_provider_name(provider.as_ref(), agent.session_provider_key().as_deref());
    let mut stdout = std::io::stdout().lock();
    let mut state = NdjsonRunState {
        session_id: Some(session_id.clone()),
        ..NdjsonRunState::default()
    };
    write_json_line(
        &mut stdout,
        &serde_json::json!({
            "type": "start",
            "session_id": session_id,
            "provider": provider_name,
            "model": provider.model(),
        }),
    )?;

    let max_turns = run_command_auto_poke_max_turns();
    let mut next_message = std::mem::take(&mut prompt.message);
    let mut result: Result<()> = Ok(());
    let mut follow_ups = RunFollowUps::default();
    let mut automatic = false;
    loop {
        agent.start_auto_poke_tracking(
            automatic && crate::todo::is_auto_poke_message(&next_message),
        );
        automatic = true;
        let turn_result = {
            let mut run_future = std::pin::pin!(agent.run_once_streaming_mpsc(
                &next_message,
                std::mem::take(&mut prompt.attachments),
                None,
                event_tx.clone(),
            ));
            let mut run_result: Option<Result<()>> = None;
            loop {
                tokio::select! {
                    result = &mut run_future, if run_result.is_none() => {
                        run_result = Some(result);
                    }
                    event = event_rx.recv() => {
                        match event {
                            Some(event) => emit_ndjson_event(&mut stdout, &mut state, event)?,
                            None => break,
                        }
                    }
                }
                if run_result.is_some() {
                    while let Ok(event) = event_rx.try_recv() {
                        emit_ndjson_event(&mut stdout, &mut state, event)?;
                    }
                    break;
                }
            }
            run_result.unwrap_or(Ok(()))
        };

        if let Err(err) = turn_result {
            result = Err(err);
            break;
        }
        if agent.auto_poke_stopped() {
            write_json_line(
                &mut stdout,
                &serde_json::json!({"type":"auto_poke_stopped", "session_id":session_id,
                    "reason":"no_tool_calls", "message":crate::todo::TOOL_FREE_POKE_NOTICE}),
            )?;
            break;
        }
        let Some(action) = follow_ups.after_turn(&session_id, max_turns).await else {
            break;
        };
        let (next, _, event) = follow_up_output(action, &session_id, &follow_ups);
        write_json_line(&mut stdout, &event)?;
        let Some(next) = next else { break };
        state.attempt_start = state.text.len();
        next_message = next;
    }

    match result {
        Ok(()) => {
            let report = RunCommandReport {
                session_id,
                provider: provider_name,
                model: provider.model(),
                text: std::mem::take(&mut state.text),
                usage: agent.last_usage().clone(),
                auto_poke_stopped: None,
                run_usage: RunUsage::collect(agent, provider.as_ref(), run_start),
            };
            state.write_done(&mut stdout, &report)
        }
        Err(err) => {
            write_json_line(
                &mut stdout,
                &serde_json::json!({
                    "type": "error",
                    "session_id": session_id,
                    "provider": provider_name,
                    "model": provider.model(),
                    "message": format!("{err:#}"),
                }),
            )?;
            Err(err)
        }
    }
}
