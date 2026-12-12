// Purpose: Preserve the conversation implementation in bounded source parts.
//! Tenant-scoped native conversation restoration for gateway turns.

use crate::agent::Agent;
use crate::message::{ContentBlock, Message, Role};
use crate::session::{Session, StoredMessage};
use anyhow::{Context, Result, ensure};
use jcode_serverless::TenantContext;
use jcode_serverless::gateway::{TurnContext, TurnRequest, TurnResult};

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct Conversation {
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    relay_history: Option<Vec<Message>>,
}

fn read_optional(ctx: &TenantContext, path: &str) -> Result<Option<Vec<u8>>> {
    match ctx.store.read_scoped(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error).context("read tenant conversation"),
    }
}

fn text_message(role: Role, text: String) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text,
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn load_history(ctx: &TenantContext, session_id: &str) -> Result<Conversation> {
    // Older prompt-only clients still get previous turns. Never consult the
    // process-global Session directory to discover another tenant's history.
    #[derive(serde::Deserialize)]
    struct Transcript {
        turns: Vec<Turn>,
        #[serde(default)]
        context: Option<TurnContext>,
        #[serde(default)]
        relay_history: Option<Vec<Message>>,
    }
    #[derive(serde::Deserialize)]
    struct Turn {
        prompt: String,
        response: String,
    }
    let mut conversation = Conversation::default();
    if let Some(bytes) = read_optional(ctx, &format!("sessions/{session_id}.json"))? {
        let transcript: Transcript =
            serde_json::from_slice(&bytes).context("decode legacy tenant transcript")?;
        if let Some(context) = transcript.context {
            return Ok(Conversation {
                messages: context
                    .history
                    .into_iter()
                    .map(serde_json::from_value)
                    .collect::<std::result::Result<_, _>>()
                    .context("decode saved native conversation")?,
                system: context.system,
                relay_history: transcript.relay_history,
            });
        }
        for turn in transcript.turns {
            conversation
                .messages
                .push(text_message(Role::User, turn.prompt));
            conversation
                .messages
                .push(text_message(Role::Assistant, turn.response));
        }
    }
    Ok(conversation)
}

pub(super) fn restore(
    ctx: &TenantContext,
    session_id: &str,
    req: &TurnRequest,
    session: &mut Session,
) -> Result<()> {
    let (history, current) = if let Some(context) = &req.context {
        let mut messages = context
            .history
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<std::result::Result<Vec<Message>, _>>()
            .context("decode native conversation history")?;
        if !messages.is_empty() {
            let durable = load_history(ctx, session_id)?;
            if let Some(baseline) = durable.relay_history {
                let mut matches = !baseline.is_empty() && messages.len() >= baseline.len();
                if matches {
                    for (submitted, prior) in messages.iter().zip(&baseline) {
                        if submitted.role != prior.role
                            || serde_json::to_value(&submitted.content)?
                                != serde_json::to_value(&prior.content)?
                        {
                            matches = false;
                            break;
                        }
                    }
                }
                if matches {
                    // The relay only saw the final text, not gateway tool
                    // rounds. Retain those native rounds and append only new
                    // relay-side context. Changed/truncated histories reset.
                    let suffix = messages.split_off(baseline.len());
                    messages = durable.messages;
                    messages.extend(suffix);
                }
            }
        }
        let current: Message = match &context.current_message {
            Some(value) => {
                serde_json::from_value(value.clone()).context("decode native current message")?
            }
            None => text_message(Role::User, req.prompt.clone()),
        };
        (
            Conversation {
                messages,
                system: context.system.clone(),
                relay_history: None,
            },
            current,
        )
    } else {
        (
            load_history(ctx, session_id)?,
            text_message(Role::User, req.prompt.clone()),
        )
    };
    ensure!(
        current.role == Role::User,
        "current gateway message must have user role"
    );
    session.system_prompt = history.system;
    session.replace_messages(
        history
            .messages
            .into_iter()
            .chain(std::iter::once(current))
            .enumerate()
            .map(|(index, message)| StoredMessage {
                id: format!("gateway-{}-{index}", session.id),
                role: message.role,
                content: message.content,
                timestamp: message.timestamp,
                tool_duration_ms: message.tool_duration_ms,
                display_role: None,
                token_usage: None,
            })
            .collect(),
    );
    Ok(())
}

/// Map an agent client event to a live display event for the relay client.
fn live_event(
    event: crate::protocol::ServerEvent,
) -> Option<jcode_serverless::gateway::LiveTurnEvent> {
    use crate::protocol::ServerEvent as E;
    use jcode_serverless::gateway::LiveTurnEvent as L;
    Some(match event {
        E::TextDelta { text } if !text.is_empty() => L::Text { text },
        E::ReasoningDelta { text } if !text.is_empty() => L::Reasoning { text },
        E::ReasoningDone { duration_secs } => L::ReasoningDone { duration_secs },
        E::ToolStart { id, name } => L::ToolStart { id, name },
        E::ToolInput { id, delta } => L::ToolInput { id, delta },
        E::ToolExec { id, .. } => L::ToolExec { id },
        E::ToolDone {
            id, output, error, ..
        } => L::ToolDone {
            id,
            is_error: error.is_some(),
            output: match error {
                Some(error) if output.is_empty() => error,
                _ => output,
            },
        },
        E::SoftInterruptInjected {
            content,
            client_ids,
            ..
        } => L::Interleaved {
            content,
            client_ids,
        },
        _ => return None,
    })
}

pub(super) async fn execute(agent: &mut Agent) -> Result<TurnResult> {
    // Run the turn already assembled above. The ordinary capture API appends a
    // text-only user message and would duplicate/drop the native current input.
    let prior_message_ids: std::collections::HashSet<_> = agent
        .session_for_history()
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect();
    let lease = agent.claim_server_turn()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    // Relay display events (text, reasoning, tools) to the live progress so the
    // submitting client renders the remote loop like a local turn.
    let report = jcode_serverless::gateway::live_event_reporter();
    let session_id = agent.session_id().to_owned();
    let mut changes = crate::bus::Bus::global().subscribe();
    let mut drain = tokio::spawn(async move {
        let Some(report) = report else {
            while rx.recv().await.is_some() {}
            return;
        };
        // Worker lane mirrors also publish here, even without a parent tool call.
        let mut last = None;
        let mut refresh = || {
            if let Some(event) = crate::serverless_todos::snapshot(&session_id, &mut last) {
                report(event);
            }
        };
        refresh();
        loop {
            tokio::select! {
                event = rx.recv() => {
                    let Some(event) = event else { break };
                    if let Some(event) = live_event(event) { report(event); }
                }
                change = changes.recv() => match change {
                    Ok(crate::bus::BusEvent::TodoStateStored(id)) if id == session_id => refresh(),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => refresh(),
                    _ => {}
                }
            }
        }
        refresh();
    });
    // Move interleaves the client posts mid-turn into the agent's soft
    // interrupt queue so they land at the next safe point, as in a local turn.
    let pump = jcode_serverless::gateway::live_interleave_taker().map(|take| {
        let queue = agent.soft_interrupt_queue();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
            loop {
                tick.tick().await;
                let pending = take();
                if pending.is_empty() {
                    continue;
                }
                let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
                for request in pending {
                    queue.push(jcode_agent_runtime::SoftInterruptMessage {
                        content: request.content,
                        images: request.images,
                        urgent: false,
                        source: jcode_agent_runtime::SoftInterruptSource::User,
                        client_id: request.client_id,
                    });
                }
            }
        })
    });
    let result = agent.continue_turn_after_failover(&lease, None, tx).await;
    if let Some(pump) = pump {
        pump.abort();
        // Interleaves that arrived after the last safe point were not
        // injected. The client restores and resends those as its next turn,
        // so drop them here rather than replay them twice.
        agent
            .soft_interrupt_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|m| m.source != jcode_agent_runtime::SoftInterruptSource::User);
    }
    // Deliver queued events. The sender drops with the turn; the timeout only
    // guards against a stray clone keeping the channel open.
    if tokio::time::timeout(std::time::Duration::from_secs(1), &mut drain)
        .await
        .is_err()
    {
        drain.abort();
    }
    result?;
    let session = agent.session_for_history();
    let messages = session.messages_for_provider_uncached();
    let response = session
        .messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant && !prior_message_ids.contains(&message.id))
        .map_or_else(String::new, |message| {
            message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        });
    Ok(TurnResult {
        usage: None,
        served_account: None,
        response,
        context: Some(TurnContext {
            worker_owns_loop: false,
            inference_binding: None,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            reasoning_effort: session.reasoning_effort.clone(),
            history: messages
                .iter()
                .map(serde_json::to_value)
                .collect::<std::result::Result<_, _>>()?,
            system: session.system_prompt.clone(),
            current_message: None,
        }),
    })
}

include!("conversation_part_01.rs");
