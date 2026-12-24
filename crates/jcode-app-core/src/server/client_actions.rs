// Purpose: Route session actions, run manual subagents and deliver prompt replies for an attached session.
// Invariants: Preserve request IDs and tool event order, honor session model overrides and use the daemon authority for compaction.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_actions_metadata_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_tests.rs
// ├── crates/jcode-app-core/src/server/client_compaction.rs
// ├── crates/jcode-app-core/src/server/client_input_shell.rs
// ├── crates/jcode-app-core/src/server/client_memory_extraction.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/input_shell_output.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/feedback_role_tests.rs
// ├── crates/jcode-app-core/src/server/input_shell_output.rs
// └── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
//! Server adapters for notifications, manual tools and session actions.
//!
//! Inbound tree: client lifecycle metadata requests -> save/rename handlers.
//! Outbound tree: Agent receipt helpers -> Session metadata commit -> notification,
//! cache invalidation and SessionRenamed/Done; failures publish Error only.
#![cfg_attr(test, allow(clippy::items_after_test_module))]

use super::{
    ClientConnectionInfo, SessionInterruptQueues, SwarmEvent, SwarmMember, SwarmState,
    VersionedPlan, broadcast_swarm_status, fanout_session_event, persist_swarm_state_for,
    queue_soft_interrupt_for_session, remove_session_channel_subscriptions,
    remove_session_from_swarm, swarm_id_for_session,
};
use crate::agent::Agent;
use crate::protocol::{FeatureToggle, NotificationType, ServerEvent};
use crate::session::Session;
use crate::util::truncate_str;
use jcode_agent_runtime::SoftInterruptSource;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

use super::SessionAgents;
type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;

const INPUT_SHELL_MAX_OUTPUT_LEN: usize = 30_000;

fn derive_subagent_description(prompt: &str) -> String {
    let words: Vec<&str> = prompt.split_whitespace().take(4).collect();
    if words.is_empty() {
        "Manual subagent".to_string()
    } else {
        words.join(" ")
    }
}

#[path = "input_shell_output.rs"]
mod input_shell_output;

#[path = "client_input_shell.rs"]
mod input_shell;
pub(super) use input_shell::handle_input_shell;

#[path = "client_notify.rs"]
mod notify;
pub(super) use notify::{
    NotifySessionContext, handle_applet_action, handle_close_applet, handle_notify_session,
};

/// Routing for future workers is metadata, so it can be updated during a turn.
pub(super) async fn set_session_agent_model(
    agent: &Arc<Mutex<Agent>>,
    session_id: &str,
    target: &str,
    model: Option<String>,
) -> anyhow::Result<crate::session::AgentModelOverrides> {
    if let Ok(mut guard) = agent.try_lock() {
        guard.set_agent_model_override(target, model)?;
        Ok(guard.session_for_split().agent_model_overrides.clone())
    } else {
        let mut session =
            crate::server::run_blocking_io(|| Session::load_startup_stub(session_id))?;
        session.set_agent_model_override(target, model)?;
        Ok(session.agent_model_overrides)
    }
}

/// Save a worker-model default in the server's own configuration, so remote
/// clients change the default that server-side workers actually use.
pub(super) async fn set_global_agent_model(
    agent: &Arc<Mutex<Agent>>,
    session_id: &str,
    target: &str,
    model: Option<String>,
) -> anyhow::Result<crate::session::AgentModelOverrides> {
    crate::config::Config::set_agent_model_default(target, model.as_deref())?;
    // Report the session's current overrides so the client view stays exact.
    if let Ok(guard) = agent.try_lock() {
        Ok(guard.session_for_split().agent_model_overrides.clone())
    } else {
        Ok(
            crate::server::run_blocking_io(|| Session::load_startup_stub(session_id))?
                .agent_model_overrides,
        )
    }
}

pub(super) async fn handle_set_subagent_model(
    id: u64,
    model: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let mut agent_guard = agent.lock().await;
    match agent_guard.set_subagent_model(model) {
        Ok(()) => {
            let _ = client_event_tx.send(ServerEvent::Done { id });
        }
        Err(error) => {
            let _ = client_event_tx.send(ServerEvent::Error {
                id,
                message: crate::util::format_error_chain(&error),
                retry_after_secs: None,
                server_resumes: false,
            });
        }
    }
}

pub(super) fn handle_run_subagent(
    id: u64,
    prompt: String,
    subagent_type: String,
    model: Option<String>,
    session_id: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let agent = Arc::clone(agent);
    let tx = client_event_tx.clone();

    crate::runtime_activity::spawn(async move {
        let description = derive_subagent_description(&prompt);
        let tool_call_id = crate::id::new_id("call");
        let tool_name = "subagent".to_string();
        let tool_input = serde_json::json!({
            "description": description,
            "prompt": prompt,
            "subagent_type": subagent_type,
            "model": model,
            "session_id": session_id,
            "command": "/subagent",
        });

        let message_id = {
            let mut agent_guard = agent.lock().await;
            match agent_guard.add_manual_tool_use(
                tool_call_id.clone(),
                tool_name.clone(),
                tool_input.clone(),
            ) {
                Ok(message_id) => message_id,
                Err(error) => {
                    let _ = tx.send(ServerEvent::Error {
                        id,
                        message: crate::util::format_error_chain(&error),
                        retry_after_secs: None,
                        server_resumes: false,
                    });
                    return;
                }
            }
        };

        let _ = tx.send(ServerEvent::ToolStart {
            id: tool_call_id.clone(),
            name: tool_name.clone(),
        });
        let _ = tx.send(ServerEvent::ToolInput {
            id: Some(tool_call_id.clone()),
            delta: tool_input.to_string(),
        });
        let _ = tx.send(ServerEvent::ToolExec {
            id: tool_call_id.clone(),
            name: tool_name.clone(),
        });

        let (registry, owner_session_id, working_dir, default_model) = {
            let agent_guard = agent.lock().await;
            (
                agent_guard.registry(),
                agent_guard.session_id().to_string(),
                agent_guard.working_dir().map(std::path::PathBuf::from),
                agent_guard.subagent_model(),
            )
        };

        let ctx = crate::tool::ToolContext {
            session_id: owner_session_id,
            message_id,
            tool_call_id: tool_call_id.clone(),
            working_dir,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: crate::tool::ToolExecutionMode::Direct,
        };

        let started = Instant::now();
        let model = model.or(default_model);
        let input = crate::tool::manual_subagent_input(
            &prompt,
            &subagent_type,
            model.as_deref(),
            session_id.as_deref(),
        );
        let result = match crate::runtime_activity::spawn(async move {
            registry.execute("swarm", input, ctx).await
        }) {
            Some(handle) => match handle.await {
                Ok(result) => result,
                Err(error) => Err(anyhow::anyhow!("Tool task panicked: {}", error)),
            },
            None => Err(anyhow::anyhow!(
                "Tool task was not admitted because the runtime is shutting down"
            )),
        };
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;

        match result {
            Ok(output) => {
                let output_text = output.output.clone();
                let _ = tx.send(ServerEvent::ToolDone {
                    id: tool_call_id.clone(),
                    name: tool_name,
                    output: output_text,
                    error: None,
                });
                let persist = {
                    let mut agent_guard = agent.lock().await;
                    agent_guard.add_manual_tool_result(tool_call_id, output, duration_ms)
                };
                if let Err(error) = persist {
                    let _ = tx.send(ServerEvent::Error {
                        id,
                        message: crate::util::format_error_chain(&error),
                        retry_after_secs: None,
                        server_resumes: false,
                    });
                    return;
                }
                let _ = tx.send(ServerEvent::Done { id });
            }
            Err(error) => {
                let error_msg = format!("Error: {}", error);
                let _ = tx.send(ServerEvent::ToolDone {
                    id: tool_call_id.clone(),
                    name: tool_name,
                    output: error_msg.clone(),
                    error: Some(error_msg.clone()),
                });
                let persist = {
                    let mut agent_guard = agent.lock().await;
                    agent_guard.add_manual_tool_error(tool_call_id, error_msg, duration_ms)
                };
                if let Err(persist_error) = persist {
                    let _ = tx.send(ServerEvent::Error {
                        id,
                        message: crate::util::format_error_chain(&persist_error),
                        retry_after_secs: None,
                        server_resumes: false,
                    });
                    return;
                }
                let _ = tx.send(ServerEvent::Done { id });
            }
        }
    });
}

#[path = "client_settings.rs"]
mod settings;
pub(super) use settings::{handle_rename_session, handle_set_feature, handle_set_session_saved};
#[path = "client_memory_extraction.rs"]
mod client_memory_extraction;
pub(super) use client_memory_extraction::handle_trigger_memory_extraction;

#[path = "session_transfer_snapshot.rs"]
mod session_transfer_snapshot;
pub(super) use session_transfer_snapshot::fork_mobile_session;
pub use session_transfer_snapshot::fork_session;
use session_transfer_snapshot::*;

#[path = "client_transfer.rs"]
mod transfer;
pub(super) use transfer::{handle_split, handle_transfer};
#[cfg(test)]
#[path = "client_actions_metadata_tests.rs"]
mod metadata_tests;

#[cfg(test)]
#[path = "client_actions_tests.rs"]
mod tests;

#[path = "client_resume_all.rs"]
mod resume_all;
pub(super) use resume_all::handle_resume_all_sessions;

#[path = "client_compaction.rs"]
mod client_compaction;
pub(super) use client_compaction::{daemon_compact_context, handle_compact};

pub(super) async fn handle_stdin_response(
    id: u64,
    request_id: String,
    input: String,
    stdin_responses: &Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Some(tx) = stdin_responses.lock().await.remove(&request_id) {
        let _ = tx.send(input);
    }
    let _ = client_event_tx.send(ServerEvent::Done { id });
}

pub(super) type AskUserResponses = Arc<
    Mutex<
        HashMap<
            String,
            tokio::sync::oneshot::Sender<Option<Vec<jcode_message_types::ask_user::AskUserAnswer>>>,
        >,
    >,
>;

pub(super) async fn handle_ask_user_response(
    id: u64,
    request_id: String,
    answers: Option<Vec<jcode_message_types::ask_user::AskUserAnswer>>,
    ask_user_responses: &AskUserResponses,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let pending = ask_user_responses.lock().await.remove(&request_id);
    match pending {
        Some(tx) => {
            let _ = tx.send(answers);
        }
        // A late dismissal needs no notice.
        None if answers.is_some() => {
            let _ = client_event_tx.send(ServerEvent::AskUserClosed {
                request_id,
                error: Some(
                    "Your answer arrived after the question closed, so the agent did not get it."
                        .to_string(),
                ),
            });
        }
        None => {}
    }
    let _ = client_event_tx.send(ServerEvent::Done { id });
}
