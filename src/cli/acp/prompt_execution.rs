//! Purpose: Execute ACP prompts and project daemon turn events to client updates.
//! Invariants: Daemon request IDs own terminal responses and caller guards release prompt admission.
//! Outbound module/file tree:
//! src/cli/acp/prompt_execution.rs
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/control.rs
//! ├── src/cli/acp/wake_relay.rs
//! └── external: serde_json [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/prompt_execution.rs
//! └── src/cli/acp.rs
use super::*;
impl AcpRuntime {
    #[cfg(test)]
    pub(super) async fn run_prompt(
        &self,
        rpc_id: Value,
        session: Arc<DaemonSession>,
        text: String,
        images: Vec<(String, String)>,
        explicit_skill: Option<String>,
    ) -> Result<()> {
        let mut guard = control::PromptGuard(Arc::clone(&session));
        let response = self
            .run_prompt_inner(rpc_id, session, text, images, explicit_skill, &mut guard)
            .await;
        self.flush_turn_signals(&guard.0).await;
        drop(guard);
        self.write_value(response?).await
    }
    pub(super) async fn run_prompt_inner(
        &self,
        rpc_id: Value,
        mut session: Arc<DaemonSession>,
        text: String,
        images: Vec<(String, String)>,
        explicit_skill: Option<String>,
        guard: &mut control::PromptGuard,
    ) -> Result<Value> {
        // A wake prompt from T3 adopts the daemon turn it announces; see `wake_relay`.
        let relay = self.claim_wake(&session, &text).await;
        // Claude Code compacts its own transcript when `/compact` reaches it as a prompt.
        let claude_code = matches!(
            session.ui_state.lock().await.provider_name.as_deref(),
            Some("Claude Code" | "claude-code")
        );
        if let Some(command) = parse_acp_slash_command(&text)
            .filter(|_| relay.is_none())
            .filter(|command| !(claude_code && matches!(command, Ok(AcpSlashCommand::Compact(_)))))
        {
            let response = match command {
                Ok(command) => self.run_session_command(&session, command).await,
                Err(error) => Err(error),
            };
            if session.cancel_requested.load(Ordering::SeqCst) {
                return Ok(
                    json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", &TurnUsage::default())}),
                );
            }
            self.write_notification(
                "session/update",
                json!({"sessionId":session.session_id,"update":agent_message_chunk(response?)}),
            )
            .await?;
            return Ok(
                json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("end_turn", &TurnUsage::default())}),
            );
        }
        let mut text = text;
        let skills = session.skills();
        let selected = match explicit_skill {
            Some(name) => Some(name),
            None if relay.is_some() => None,
            None => match resolve_acp_skill_invocation(&skills, &text) {
                Some((name, prompt)) => {
                    text = prompt.unwrap_or_else(String::new);
                    Some(name)
                }
                None => None,
            },
        };
        if let Some(name) = selected {
            let Some(skill) = skills.get(&name) else {
                return Ok(json!({"jsonrpc":"2.0","id":rpc_id,"error":{
                    "code":JSONRPC_INVALID_PARAMS,"message":format!("Unknown skill: {name}")}}));
            };
            let notice = format!("Activated skill: {} - {}", skill.name, skill.description);
            *session.active_skill.lock().await = Some(name);
            self.write_notification("session/update",json!({"sessionId":session.session_id,"update":agent_message_chunk(format!("{notice}\n\n"))})).await?;
            if text.trim().is_empty() && images.is_empty() {
                return Ok(
                    json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("end_turn", &TurnUsage::default())}),
                );
            }
        }
        let active_skill = session.active_skill.lock().await.clone();
        let planning = session.ui_state.lock().await.planning_mode;
        let mut prompt_id = relay.unwrap_or_else(|| session.next_id());
        if session.cancel_requested.load(Ordering::SeqCst) {
            return Ok(
                json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", &TurnUsage::default())}),
            );
        }
        // Set once a daemon loss cut the turn: from then on every send repeats this
        // reminder, never the prompt, which would run a second time.
        let mut continuation: Option<String> = None;
        let message = |id, continuation: &Option<String>| Request::Message {
            id,
            jarvis_voice: false,
            content: continuation
                .as_ref()
                .map_or(text.clone(), |_| String::new()),
            images: continuation.as_ref().map_or(images.clone(), |_| Vec::new()),
            system_reminder: (continuation.clone())
                .or_else(|| planning.then(|| PLAN_MODE_REMINDER.to_string())),
            active_skill: active_skill.clone(),
            no_reply: false,
            typed: None,
        };
        // An earlier prompt here stopped before its turn ended: never queue behind that.
        let behind_own_turn = session.begin_own_turn(prompt_id).is_some();
        session.set_active_prompt(prompt_id);
        let mut queue = PromptQueue::default();
        // A send that found the daemon gone: the loop reattaches, then sends there.
        let mut lost = None;
        if relay.is_none()
            && let Err(error) = session.send_turn(&message(prompt_id, &None)).await
        {
            if !daemon_events::daemon_connection_lost(&error) {
                return Err(error);
            }
            session.prompt_queued.store(true, Ordering::SeqCst);
            queue.retry_at = Some(tokio::time::Instant::now());
            lost = Some(error);
        }
        let mut mapper = EventMapper::new(session.session_id.clone(), self.profile)
            .with_client_capabilities(self.client.capabilities())
            .with_activity(Arc::clone(&session.activity))
            .with_mcp_servers(&session.mcp_servers);
        let mut outcome = TurnOutcome::default();
        let mut usage = TurnUsage::new(self.profile);
        // In plan mode the reply after the last tool call is the plan.
        let mut plan = String::new();
        // What the prompt had gathered when its follow-up was first refused.
        let mut kept: Option<(TurnOutcome, TurnUsage, String)> = None;
        self.open_steering(&session, prompt_id).await;
        // A server reload ends the turn early and then drops the connection.
        // Its ends are held until the next daemon says whether it was interrupted.
        let mut reloading = false;
        let mut held = Vec::new();
        let mut held_until = tokio::time::Instant::now();
        loop {
            let read = match (lost.take(), queue.retry_at) {
                (Some(error), _) => Err(error),
                (None, None) if !held.is_empty() => {
                    match tokio::time::timeout_at(held_until, session.read_event()).await {
                        Ok(read) => read,
                        // The daemon stayed up after all: the held ends are real.
                        Err(_) => {
                            reloading = false;
                            session.deferred_extend(std::mem::take(&mut held));
                            continue;
                        }
                    }
                }
                (None, None) => session.read_event().await,
                (None, Some(at)) => match wait_queued(&session, at).await {
                    Err(error) => Err(error),
                    Ok(Queued::Event(event)) => Ok(*event),
                    Ok(Queued::Retry) => {
                        let next = session.next_id();
                        let followup = self.retry_turn(&session, next).await;
                        // A follow-up is ours to approve too, also on a reattached session.
                        session.begin_own_turn(next);
                        session.set_active_prompt(next);
                        if followup.is_none() {
                            prompt_id = next;
                        }
                        queue.retry_at = None;
                        // From here a cancel must reach the daemon: this send may start the turn.
                        session.prompt_queued.store(false, Ordering::SeqCst);
                        let resend = followup.unwrap_or_else(|| message(next, &continuation));
                        match session.send_turn(&resend).await {
                            Ok(()) => continue,
                            Err(_) if session.cancel_requested.load(Ordering::SeqCst) => {}
                            Err(error) if daemon_events::daemon_connection_lost(&error) => {
                                session.prompt_queued.store(true, Ordering::SeqCst);
                                queue.retry_at = Some(tokio::time::Instant::now());
                                lost = Some(error);
                                continue;
                            }
                            Err(error) => return Err(error),
                        }
                        return self.end_queued_cancelled(&session, rpc_id, &usage).await;
                    }
                    Ok(Queued::Cancelled) => {
                        return self.end_queued_cancelled(&session, rpc_id, &usage).await;
                    }
                },
            };
            let event = match read {
                Ok(event) => event,
                Err(error) if daemon_events::daemon_connection_lost(&error) => {
                    crate::logging::info(&format!(
                        "ACP: daemon went away during prompt {prompt_id} of session {}; reattaching",
                        session.session_id
                    ));
                    let Some(next) = self.reattach_after_daemon_loss(&session, true).await else {
                        session.end_own_turn();
                        self.close_steering(&session).await?;
                        if session.cancel_requested.load(Ordering::SeqCst) {
                            return Ok(
                                json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", &usage)}),
                            );
                        }
                        return Err(error.context(
                            "the Jcode daemon went away during the turn and did not come back",
                        ));
                    };
                    // The turn that ran may be another client's or the daemon's own.
                    let started = outcome.started && !session.in_peer_turn();
                    let ours = |offer: &crate::protocol::ReloadRecoverySnapshot| match &continuation
                    {
                        Some(sent) => crate::tool::selfdev::same_interrupted_turn(
                            sent,
                            &offer.continuation_message,
                        ),
                        None => relay.is_some() || (started && !offer.automatic),
                    };
                    // After the swap above, a cancel reaches `next`; before it, the old session.
                    let cancelled = session.cancel_requested.load(Ordering::SeqCst);
                    *guard = control::PromptGuard(Arc::clone(&next));
                    self.spawn_idle_events(Arc::clone(&next));
                    self.move_steering(&session, &next).await;
                    session = next;
                    if cancelled {
                        // Cancelled while reattaching: do not resume the turn.
                        session.end_own_turn();
                        self.close_steering(&session).await?;
                        return Ok(
                            json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", &usage)}),
                        );
                    }
                    reloading = false;
                    let held = std::mem::take(&mut held);
                    if queue.retry_at.is_some() && continuation.is_none() {
                        // The daemon never ran this message: send it now.
                        session.prompt_queued.store(true, Ordering::SeqCst);
                        queue.retry_at = Some(tokio::time::Instant::now());
                        continue;
                    }
                    queue.retry_at = None;
                    if let Some(offer) = session.reload_recovery.clone().filter(ours) {
                        continuation = Some(offer.continuation_message);
                        // Sent verbatim: the daemon matches its recovery intent and runs it once.
                        let next = session.next_id();
                        prompt_id = next;
                        session.begin_own_turn(next);
                        session.set_active_prompt(next);
                        self.open_steering(&session, next).await;
                        outcome = TurnOutcome::default();
                        usage.begin_call();
                        plan.clear();
                        let sent = if session.cancel_requested.load(Ordering::SeqCst) {
                            Err(anyhow::anyhow!(
                                "cancelled before the continuation was sent"
                            ))
                        } else {
                            session.send_turn(&message(next, &continuation)).await
                        };
                        match sent {
                            Err(_) if session.cancel_requested.load(Ordering::SeqCst) => {
                                session.end_own_turn();
                                self.close_steering(&session).await?;
                                return Ok(
                                    json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", &usage)}),
                                );
                            }
                            // That daemon went away too: reattach to the next one.
                            Err(error) if daemon_events::daemon_connection_lost(&error) => {
                                lost = Some(error);
                            }
                            sent => sent?,
                        }
                    } else if !held.is_empty() {
                        // Nothing was interrupted: the turn had finished.
                        session.begin_own_turn(prompt_id);
                        session.set_active_prompt(prompt_id);
                        session.deferred_extend(held);
                    } else {
                        // Never sent again: without a request-scoped rejection, a turn
                        // that ran but lost its end looks the same and would run twice.
                        session.end_own_turn();
                        self.close_steering(&session).await?;
                        anyhow::bail!(
                            "the Jcode daemon restarted during the turn and had no interrupted turn to resume. Check the conversation before you send the message again."
                        );
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            if turn_signal::is_signal(&event) {
                self.write_turn_signal(&session, &event).await?;
                continue;
            }
            match &event {
                ServerEvent::Reloading { .. } => {
                    reloading = true;
                    continue;
                }
                ServerEvent::Done { id } | ServerEvent::Error { id, .. }
                    if reloading && self.owns_turn(&session, *id).await =>
                {
                    if held.is_empty() {
                        held_until = tokio::time::Instant::now() + RELOAD_EXIT_WAIT;
                    }
                    held.push(event);
                    continue;
                }
                _ => {}
            }
            // The turn we wait behind is not ours: it shows, but does not count.
            let waiting = queue.retry_at.is_some();
            if planning && !waiting {
                match &event {
                    ServerEvent::TextDelta { text } => plan.push_str(text),
                    ServerEvent::TextReplace { text } => plan.clone_from(text),
                    ServerEvent::TextSuffixReplace { old_text, new_text } => {
                        crate::message::replace_text_suffix(&mut plan, old_text, new_text);
                    }
                    ServerEvent::ToolStart { .. } | ServerEvent::RetryRollback { .. } => {
                        plan.clear()
                    }
                    _ => {}
                }
            }
            if self.profile.is_extended() {
                self.write_jcode_extension_event(&session.session_id, &event)
                    .await?;
            }
            // Done ends the prompt only once steers are delivered (jcode_ext.rs);
            // their notes and injections go out through forward_daemon_event.
            if self.observe_steering(&session, &event).await? {
                break;
            }
            if !waiting {
                outcome.observe(&event, prompt_id);
            }
            if let Some(note) = mapper.retry_note(&event) {
                self.write_notification(
                    "session/update",
                    json!({"sessionId":session.session_id,"update":note}),
                )
                .await?;
            }
            // Turn ends and provider calls are handled below, not mapped.
            mapper.observe_boundary(&event);
            match event {
                // The turn we wait behind ended (or failed): send ours now.
                // Its failure still shows: it may be a wake the client never saw start.
                event @ (ServerEvent::Done { .. }
                | ServerEvent::Interrupted
                | ServerEvent::TurnStopped { .. }
                | ServerEvent::Error { .. })
                    if waiting =>
                {
                    queue.retry_at = Some(tokio::time::Instant::now());
                    self.forward_daemon_event(&session, &mut mapper, event)
                        .await?;
                }
                ServerEvent::Ack { .. } | ServerEvent::Done { .. } => {}
                ServerEvent::Interrupted
                | ServerEvent::TurnStopped { .. }
                | ServerEvent::ProviderGuardrail { .. } => {}
                // The daemon is in a turn it started itself (a woken background
                // task, a worker's report). Queue behind it, like Claude Code. A
                // continuation waits too: the daemon ends it if another client's ran.
                ServerEvent::Error { id, message, .. }
                    if daemon_busy(&message)
                        && self.owns_turn(&session, id).await
                        && !(behind_own_turn && id == prompt_id)
                        && !session.cancel_requested.load(Ordering::SeqCst) =>
                {
                    session.prompt_queued.store(true, Ordering::SeqCst);
                    // Events since a resend were the other turn's. A refused follow-up
                    // keeps what the prompt's own turn gathered, and nothing since.
                    (outcome, usage, plan) = if id == prompt_id {
                        (
                            TurnOutcome::default(),
                            TurnUsage::new(self.profile),
                            String::new(),
                        )
                    } else {
                        kept.get_or_insert((outcome, usage, plan)).clone()
                    };
                    let wait = queue.backoff();
                    crate::logging::info(&format!(
                        "ACP: prompt {id} waits behind a turn session {} started itself; retry in {wait:?}",
                        session.session_id
                    ));
                    queue.retry_at = Some(tokio::time::Instant::now() + wait);
                }
                ServerEvent::Error {
                    id,
                    message,
                    retry_after_secs,
                    server_resumes,
                } if self.owns_turn(&session, id).await => {
                    session.end_own_turn();
                    self.close_steering(&session).await?;
                    self.push_account_usage(&session.session_id);
                    if session.cancel_requested.load(Ordering::SeqCst) {
                        return Ok(json!({"jsonrpc":"2.0","id":rpc_id,
                            "result":prompt_response("cancelled", &usage)}));
                    } else {
                        let mut error = json!({"code":JSONRPC_SERVER_ERROR,"message":message});
                        if !daemon_busy(&message)
                            && let Some(data) =
                                jcode_ext::rate_limit_data(retry_after_secs, server_resumes)
                        {
                            error["data"] = data;
                        }
                        return Ok(json!({"jsonrpc":"2.0","id":rpc_id,"error":error}));
                    }
                }
                ServerEvent::KvCacheRequest { .. } | ServerEvent::RetryRollback { .. } => {
                    if outcome.acked && !waiting {
                        usage.begin_call();
                    }
                }
                other => {
                    match &other {
                        ServerEvent::TokenUsage { .. } if waiting => {}
                        ServerEvent::MessageEnd { .. } if outcome.acked => usage.message_end(),
                        // Counters before the ack belong to an earlier turn.
                        ServerEvent::TokenUsage { .. } if !outcome.acked => continue,
                        ServerEvent::TokenUsage { .. } => {
                            // ACP inputTokens excludes cache (usage.rs); OpenAI-style input contains it.
                            let provider = session.ui_state.lock().await.provider_name.clone();
                            // A stale, duplicate or partial snapshot has no context to report.
                            if usage
                                .observe_snapshot(&other, provider.as_deref().unwrap_or(""))
                                .is_none()
                            {
                                continue;
                            }
                        }
                        _ => {}
                    }
                    self.forward_daemon_event(&session, &mut mapper, other)
                        .await?;
                }
            }
        }
        session.end_own_turn();
        let stop = outcome.stop_reason(session.cancel_requested.load(Ordering::SeqCst));
        if stop == "end_turn" && !plan.trim().is_empty() {
            // T3 Code shows a markdown plan_update as the proposed plan.
            let plan = json!({"type":"markdown","planId":format!("jcode-plan-{prompt_id}"),"content":plan.trim()});
            self.write_notification(
                "session/update",
                json!({"sessionId":session.session_id,"update":{"sessionUpdate":"plan_update","plan":plan}}),
            )
            .await?;
        }
        self.push_account_usage(&session.session_id);
        Ok(json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response(stop, &usage)}))
    }
}

/// How long a reloading daemon may stay connected after ending the turn.
/// It waits at most a few seconds for other sessions before it restarts.
const RELOAD_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// A prompt waiting behind a turn the daemon started itself.
#[derive(Default)]
struct PromptQueue {
    /// When to send the message again; `None` while it is not queued.
    retry_at: Option<tokio::time::Instant>,
    attempts: u32,
}
impl PromptQueue {
    /// 250 ms, then doubling to 2 s. A resend waits in the daemon until the
    /// running turn lets go, so this only spaces out the rejections.
    fn backoff(&mut self) -> std::time::Duration {
        let millis = (250u64 << self.attempts.min(3)).min(2000);
        self.attempts += 1;
        std::time::Duration::from_millis(millis)
    }
}

enum Queued {
    Event(Box<ServerEvent>),
    Retry,
    Cancelled,
}

/// While queued, events of the running turn still stream to the client.
async fn wait_queued(session: &DaemonSession, retry_at: tokio::time::Instant) -> Result<Queued> {
    let cancelled = session.cancel_notify.notified();
    tokio::pin!(cancelled);
    cancelled.as_mut().enable();
    if session.cancel_requested.load(Ordering::SeqCst) {
        return Ok(Queued::Cancelled);
    }
    // Dropping a pending read is safe: a partial frame stays in `wire_frame`.
    tokio::select! {
        biased;
        _ = &mut cancelled => Ok(Queued::Cancelled),
        _ = tokio::time::sleep_until(retry_at) => Ok(Queued::Retry),
        event = session.read_event() => Ok(Queued::Event(Box::new(event?))),
    }
}
