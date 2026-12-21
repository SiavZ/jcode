// Purpose: Preserve the conversation implementation in bounded source parts.
//! Tenant-scoped native conversation restoration for gateway turns.

use crate::agent::Agent;
use crate::message::{ContentBlock, Message, Role};
use crate::session::{Session, StoredMessage};
use anyhow::{Context, Result, ensure};
use jcode_serverless::TenantContext;
use jcode_serverless::gateway::{TurnContext, TurnRequest, TurnResult};
use std::collections::BTreeMap;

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
    match ctx.store().read_scoped(path) {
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

// Local timestamps and tool durations can differ between the relay and gateway.
fn same_message(a: &Message, b: &Message) -> Result<bool> {
    Ok(a.role == b.role && serde_json::to_value(&a.content)? == serde_json::to_value(&b.content)?)
}

fn starts_with(messages: &[Message], prefix: &[Message]) -> Result<bool> {
    if messages.len() < prefix.len() {
        return Ok(false);
    }
    for (message, prior) in messages.iter().zip(prefix) {
        if !same_message(message, prior)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// take_relayed_round can split a native assistant message containing several
// calls into one assistant/user pair per receipt. Only the first gets the text.
fn split_receipts_len(reply: &[Message], rounds: &[Message]) -> Result<Option<usize>> {
    let mut native = rounds.iter();
    // An odd trailing message is not a receipt pair and stays in the new input.
    let (pairs, _) = reply.as_chunks::<2>();
    let mut echoed = pairs.iter();
    let mut consumed = 0;
    while let Some(assistant) = native.next() {
        let blocks = assistant.content.as_slice();
        let first = usize::from(matches!(blocks.first(), Some(ContentBlock::Text { .. })));
        if assistant.role != Role::Assistant || first == blocks.len() {
            return Ok(None);
        }
        for (index, block) in blocks[first..].iter().enumerate() {
            let (ContentBlock::ToolUse { id, .. }, Some(result), Some([call, receipt])) =
                (block, native.next(), echoed.next())
            else {
                return Ok(None);
            };
            let expected = if index == 0 {
                &blocks[..=first]
            } else {
                std::slice::from_ref(block)
            };
            if call.role != Role::Assistant
                || serde_json::to_value(&call.content)? != serde_json::to_value(expected)?
                || result.role != Role::User
                || !matches!(result.content.as_slice(), [ContentBlock::ToolResult { tool_use_id, .. }] if tool_use_id == id)
                || !same_message(receipt, result)?
            {
                return Ok(None);
            }
            consumed += 2;
        }
    }
    Ok(Some(consumed))
}

/// Number of submitted messages already represented by the native checkpoint.
fn relay_prefix_len(
    submitted: &[Message],
    baseline: &[Message],
    native: &[Message],
) -> Result<Option<usize>> {
    let Some((answer, input)) = baseline.split_last() else {
        return Ok(None);
    };
    // Always verify the entire prior request, including the part that the
    // gateway summarized. A matching prompt alone is not continuity evidence.
    if submitted.len() < baseline.len() || !starts_with(submitted, input)? {
        return Ok(None);
    }
    let reply = &submitted[input.len()..];
    if same_message(answer, &reply[0])? {
        return Ok(Some(baseline.len())); // Text-only relay.
    }

    // Streaming relays also record the tool rounds before the final text.
    // Anchor those rounds to the native turn, not an arbitrary occurrence of
    // the answer. Missing, edited or truncated receipts must not restore it.
    let Some(prompt) = input.last() else {
        return Ok(None);
    };
    if reply[0].role != Role::Assistant
        || !reply[0]
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolUse { .. }))
    {
        return Ok(None);
    }
    let Some(start) = native.iter().rposition(|m| {
        m.role == Role::User
            && !m
                .content
                .iter()
                .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
    }) else {
        return Ok(None);
    };
    let [native_prompt, rounds @ .., native_answer] = &native[start..] else {
        return Ok(None);
    };
    if rounds.last().is_none_or(|m| m.role != Role::User)
        || answer.role != Role::Assistant
        || !same_message(prompt, native_prompt)?
        || !same_message(answer, native_answer)?
    {
        return Ok(None);
    }
    let echoed = if starts_with(reply, rounds)? {
        rounds.len()
    } else if let Some(count) = split_receipts_len(reply, rounds)? {
        count
    } else {
        return Ok(None);
    };
    let Some(final_message) = reply.get(echoed) else {
        return Ok(None);
    };
    Ok(same_message(answer, final_message)?.then_some(baseline.len() + echoed))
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
        // Direct phone history is already the exact durable native history.
        if !messages.is_empty() && ctx.mobile_workspace(session_id).is_none() {
            let durable = load_history(ctx, session_id)?;
            if let Some(baseline) = &durable.relay_history
                && let Some(consumed) = relay_prefix_len(&messages, baseline, &durable.messages)?
            {
                let suffix = messages.split_off(consumed);
                messages = durable.messages;
                messages.extend(suffix);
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
        E::RetryRollback { attempt, max } => L::RetryRollback { attempt, max },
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
            display_role,
            client_ids,
            ..
        } => L::Interleaved {
            content,
            // On this local event None denotes ordinary human input. On the
            // gateway wire it means an old sender with unknown provenance.
            display_role: Some(display_role.unwrap_or_else(|| "user".into())),
            client_ids,
        },
        _ => return None,
    })
}

pub(super) async fn execute(
    agent: &mut Agent,
    endpoint: Option<std::sync::Arc<super::swarm::Endpoint>>,
) -> Result<TurnResult> {
    // Run the turn already assembled above. The ordinary capture API appends a
    // text-only user message and would duplicate/drop the native current input.
    let prior_message_ids: std::collections::HashSet<_> = agent
        .session_for_history()
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect();
    let lease = agent.claim_server_turn()?;
    if let Some(root) = endpoint.clone() {
        lease
            .swarm_nudge
            .watch(move || root.active_workers_for_root());
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    // Relay display events (text, reasoning, tools) to the live progress so the
    // submitting client renders the remote loop like a local turn.
    let report = jcode_serverless::gateway::live_event_reporter();
    let preview = jcode_serverless::gateway::live_video_preview_reporter();
    let report_workers = jcode_serverless::gateway::live_worker_reporter();
    let report_execution = jcode_serverless::gateway::live_execution_reporter();
    let session_id = agent.session_id().to_owned();
    let mut changes = crate::bus::Bus::global().subscribe();
    let mut drain = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        let (Some(report), Some(report_workers)) = (report, report_workers) else {
            while rx.recv().await.is_some() {}
            return;
        };
        // Worker lane mirrors also publish here, even without a parent tool call.
        let mut last = None;
        let sample_workers = || {
            let workers = endpoint
                .as_ref()
                .map_or_else(BTreeMap::new, |e| e.live_statuses());
            let active = !workers.is_empty();
            report_workers(workers);
            active
        };
        let mut refresh = || {
            if let Some(event) = crate::serverless_todos::snapshot_with_workers(
                &session_id,
                &mut last,
                endpoint
                    .as_ref()
                    .map_or_else(BTreeMap::new, |e| e.statuses()),
            ) {
                report(event);
            }
            sample_workers()
        };
        // The submitting device is not necessarily the selected executor.
        // Follow env switches/reconnections, including during long tools.
        let sample_execution = || async {
            if let Some(report) = &report_execution {
                report(
                    super::remote_exec::selected_worker_usage(&session_id, None)
                        .await
                        .0,
                );
            }
        };
        sample_execution().await;
        let mut active = refresh();
        // Worker counters replace the previous sample. Only card and tool
        // changes append a Todos event, as required by older clients.
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.reset();
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if active { active = sample_workers(); }
                    sample_execution().await;
                }
                event = rx.recv() => {
                    let Some(event) = event else { break };
                    if let crate::protocol::ServerEvent::StatusDetail { detail } = &event
                        && detail == crate::message::video::PREVIEW
                        && let Some(preview) = &preview
                    {
                        preview();
                    }
                    if let Some(event) = live_event(event) { report(event); }
                }
                change = changes.recv() => match change {
                    Ok(crate::bus::BusEvent::TodoStateStored(id)) if id == session_id => active = refresh(),
                    Ok(crate::bus::BusEvent::ToolUpdated(event))
                        if endpoint.as_ref().is_some_and(|e| e.tool_activity(&event)) => active = refresh(),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if let Some(e) = &endpoint { e.clear_activity(); }
                        active = refresh();
                    }
                    _ => {}
                }
            }
        }
        refresh();
        sample_execution().await;
    }));
    // Move interleaves the client posts mid-turn into the agent's soft
    // interrupt queue so they land at the next safe point, as in a local turn.
    // A cancelled gateway future drops its join handles without stopping
    // their tasks. Keep the pump scoped to the turn instead of detaching it.
    let mut pumps = tokio::task::JoinSet::new();
    if let Some(mut inbox) = jcode_serverless::gateway::live_interleave_receiver() {
        let queue = agent.soft_interrupt_queue();
        let session_id = agent.session_id().to_owned();
        pumps.spawn(async move {
            loop {
                enqueue_interleaves(&session_id, &queue, inbox.recv().await);
            }
        });
    }
    let result = agent.continue_turn_after_failover(&lease, None, tx).await;
    if !pumps.is_empty() {
        pumps.shutdown().await;
        // Interleaves that arrived after the last safe point were not
        // injected. The client restores and resends those as its next turn,
        // so drop them here rather than replay them twice.
        agent
            .soft_interrupt_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|m| {
                !matches!(
                    m.source,
                    jcode_agent_runtime::SoftInterruptSource::User
                        | jcode_agent_runtime::SoftInterruptSource::JarvisUser
                )
            });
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
    // A fresh agent restores this context next turn. Don't resurrect the
    // entire transcript that just triggered compaction.
    let messages = agent.gateway_continuation_history().await;
    let session = agent.session_for_history();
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
            jarvis: None,
            worker_owns_loop: false,
            worker_handles_tools: false,
            inference_binding: None,
            feedback_enabled: false,
            supports_inline_html: false,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            allow_model_fallback: None,
            retry_recoverable_rate_limits: false,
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

fn enqueue_interleaves(
    session_id: &str,
    queue: &jcode_agent_runtime::SoftInterruptQueue,
    pending: Vec<jcode_serverless::gateway::InterleaveRequest>,
) {
    if pending.is_empty() {
        return;
    }
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    for request in pending {
        queue.push(jcode_agent_runtime::SoftInterruptMessage {
            content: request.content,
            images: request.images,
            urgent: false,
            source: if request.display_role.as_deref() == Some("jarvis_user") {
                jcode_agent_runtime::SoftInterruptSource::JarvisUser
            } else {
                jcode_agent_runtime::SoftInterruptSource::User
            },
            client_id: request.client_id,
        });
    }
    drop(queue);
    crate::wait_registry::notify_user_input(session_id);
}

#[cfg(test)]
#[path = "conversation/checkpoint_tests.rs"]
mod checkpoint_tests;

include!("conversation_part_01.rs");
