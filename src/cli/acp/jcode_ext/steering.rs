// Purpose: Queue user messages into a running turn and track their delivery.
// Invariants: A steer accepted by _jcode/steer is meant to be reported as injected, run as a follow-up turn or cancelled.
// Outbound module/file tree:
// src/cli/acp/jcode_ext/steering.rs
// ├── crates/jcode-base/src/id.rs
// ├── external: std [runtime]
// └── src/cli/acp/jcode_ext.rs
use super::*;

struct PendingSteer {
    client_id: String,
    request_id: u64,
    content: String,
    images: Vec<(String, String)>,
}

/// Steering state of one `session/prompt`. The async lock is held while a steer
/// is written, so a turn never closes between a steer's admission and its send.
#[derive(Default)]
pub(super) struct SteerState {
    open: bool,
    turns: Vec<u64>,
    pending: Vec<PendingSteer>,
    cancel_id: Option<u64>,
    /// The last follow-up message, sent again when a busy daemon refuses it.
    followup: Option<Request>,
}

impl AcpRuntime {
    /// `_jcode/steer`: queue a user message into the running turn of a session.
    pub(in crate::cli::acp) async fn handle_steer(&self, message: JsonRpcMessage) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let parsed = required_session_id(&message.params)
            .and_then(|session| Ok((session, prompt_from_params(&message.params)?)));
        let (session_id, (content, images)) = match parsed {
            Ok(value) => value,
            Err(error) => {
                return self
                    .write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await;
            }
        };
        let Some(session) = self.sessions.lock().await.get(&session_id).cloned() else {
            return self
                .write_error_value(
                    id,
                    JSONRPC_INVALID_PARAMS,
                    format!("Unknown ACP session id: {session_id}"),
                )
                .await;
        };
        let client_id = message.params["clientId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| crate::id::new_id("steer"));
        let urgent = message.params["urgent"].as_bool().unwrap_or(false);
        let mut state = session.ext.steer.lock().await;
        // A prompt queued behind another turn would steer that turn. Decline when
        // its approvals are not ours to ask, so the steer runs as the next prompt.
        if !state.open
            || !session.prompt_running.load(Ordering::SeqCst)
            || (session.prompt_queued.load(Ordering::SeqCst) && !self.routes_idle_approvals())
            || session.in_peer_turn()
            || session.cancel_requested.load(Ordering::SeqCst)
            // The turn ended and the daemon is being asked what it still queues:
            // its reply would not cover a steer that arrives now.
            || state.cancel_id.is_some()
        {
            drop(state);
            return self.write_no_active_turn(id).await;
        }
        let request_id = session.next_id();
        let sent = session
            .send(&Request::SoftInterrupt {
                id: request_id,
                content: content.clone(),
                jarvis_voice: false,
                images: images.clone(),
                urgent,
                client_id: Some(client_id.clone()),
            })
            .await;
        if sent.is_err() {
            drop(state);
            return self.write_no_active_turn(id).await;
        }
        state.pending.push(PendingSteer {
            client_id: client_id.clone(),
            request_id,
            content,
            images,
        });
        drop(state);
        self.write_result(id, json!({"queued": true, "clientId": client_id}))
            .await
    }

    async fn write_no_active_turn(&self, id: Value) -> Result<()> {
        self.write_value(
            json!({"jsonrpc":"2.0","id":id,"error":{"code":JSONRPC_SERVER_ERROR,
            "message":"No running turn to steer; send it with session/prompt",
            "data":{"jcode":{"kind":"no_active_turn"}}}}),
        )
        .await
    }

    async fn write_steer_update(
        &self,
        session: &DaemonSession,
        steer: &PendingSteer,
        status: &str,
        point: Option<&str>,
    ) -> Result<()> {
        let mut params = json!({"sessionId":session.session_id,"clientId":steer.client_id,
            "status":status,"content":steer.content});
        if let Some(point) = point {
            params["point"] = json!(point);
        }
        self.write_ext_notes(vec![(STEER, "_jcode/steer_update", params)])
            .await
    }

    /// A `session/prompt` starts: it owns `prompt_id` and accepts steers. The
    /// daemon may still queue steers from before, so they stay pending.
    pub(in crate::cli::acp) async fn open_steering(&self, session: &DaemonSession, prompt_id: u64) {
        let mut state = session.ext.steer.lock().await;
        *state = SteerState {
            open: true,
            turns: vec![prompt_id],
            pending: std::mem::take(&mut state.pending),
            ..SteerState::default()
        };
    }

    /// A refused message goes out again as `new`, the only turn left to wait for.
    /// Returns that message when it is a follow-up, not the prompt's own.
    pub(in crate::cli::acp) async fn retry_turn(
        &self,
        session: &DaemonSession,
        new: u64,
    ) -> Option<Request> {
        let mut state = session.ext.steer.lock().await;
        state.turns = vec![new];
        if let Some(Request::Message { id, .. }) = &mut state.followup {
            *id = new;
        }
        state.followup.clone()
    }

    /// The prompt moved to a reattached session. Its undelivered steers go along:
    /// the next daemon restores its queue, so only that daemon knows their fate.
    pub(in crate::cli::acp) async fn move_steering(
        &self,
        old: &DaemonSession,
        new: &DaemonSession,
    ) {
        let previous = std::mem::take(&mut *old.ext.steer.lock().await);
        *new.ext.steer.lock().await = SteerState {
            open: true,
            cancel_id: None,
            ..previous
        };
    }

    /// Whether `id` is a daemon turn this prompt owns: its own or a steer's follow-up.
    pub(in crate::cli::acp) async fn owns_turn(&self, session: &DaemonSession, id: u64) -> bool {
        session.ext.steer.lock().await.turns.contains(&id)
    }

    /// Report steers the daemon injected. Called from the shared event path
    /// (`forward_daemon_event`), so a steer that lands after its prompt ended
    /// still gets its one `_jcode/steer_update`.
    pub(in crate::cli::acp) async fn report_injected_steers(
        &self,
        session: &DaemonSession,
        event: &ServerEvent,
    ) -> Result<()> {
        let ServerEvent::SoftInterruptInjected {
            client_ids, point, ..
        } = event
        else {
            return Ok(());
        };
        let mut state = session.ext.steer.lock().await;
        for client_id in client_ids {
            let Some(index) = state.pending.iter().position(|s| &s.client_id == client_id) else {
                continue;
            };
            let steer = state.pending.remove(index);
            // An idle daemon starts a new turn from a late steer; this prompt owns it.
            if point == "turn_start" && state.open {
                state.turns.push(steer.request_id);
            }
            self.write_steer_update(session, &steer, "injected", Some(point))
                .await?;
        }
        Ok(())
    }

    /// Track steer delivery. Returns true when the prompt may finish: every
    /// owned turn is done and no steer is still undelivered.
    pub(in crate::cli::acp) async fn observe_steering(
        &self,
        session: &DaemonSession,
        event: &ServerEvent,
    ) -> Result<bool> {
        let mut state = session.ext.steer.lock().await;
        match event {
            ServerEvent::Done { id } => {
                state.turns.retain(|turn| turn != id);
            }
            ServerEvent::SoftInterruptsCancelled { id, cancelled, .. }
                if state.cancel_id == Some(*id) =>
            {
                state.cancel_id = None;
                let cancelling = session.cancel_requested.load(Ordering::SeqCst);
                // The daemon refused a steer that it neither queued nor injected.
                let (missed, refused): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
                    .into_iter()
                    .partition(|s| !cancelling && cancelled.contains(&s.client_id));
                let mut status = "cancelled";
                let mut failed = None;
                if !missed.is_empty() {
                    // The turn ended before a safe point: run them as a follow-up turn.
                    // One for all, since the daemon refuses a message during a turn.
                    let turn = session.next_id();
                    let planning = session.ui_state.lock().await.planning_mode;
                    let contents: Vec<&str> = missed.iter().map(|s| s.content.as_str()).collect();
                    let message = Request::Message {
                        id: turn,
                        jarvis_voice: false,
                        content: contents.join("\n\n"),
                        images: missed.iter().flat_map(|s| s.images.clone()).collect(),
                        system_reminder: planning.then(|| PLAN_MODE_REMINDER.to_string()),
                        active_skill: None,
                        no_reply: false,
                        typed: None,
                    };
                    match session.send_turn(&message).await {
                        Ok(()) => {
                            state.turns.push(turn);
                            state.followup = Some(message);
                            status = "followup_turn";
                        }
                        // A user cancel stopped the send: the prompt ends as cancelled.
                        Err(_) if session.cancel_requested.load(Ordering::SeqCst) => {}
                        Err(error) => failed = Some(error),
                    }
                }
                for (steers, status) in [(&missed, status), (&refused, "cancelled")] {
                    for steer in steers {
                        self.write_steer_update(session, steer, status, None)
                            .await?;
                    }
                }
                if let Some(error) = failed {
                    return Err(error);
                }
            }
            _ => return Ok(false),
        }
        if !state.turns.is_empty() || state.cancel_id.is_some() {
            return Ok(false);
        }
        if state.pending.is_empty() {
            state.open = false;
            return Ok(true);
        }
        // Undelivered steers: the daemon either still queues them or is starting a
        // turn from one. Its cancel reply, ordered after the steers, tells which.
        let cancel = session.next_id();
        session
            .send(&Request::CancelSoftInterrupts {
                id: cancel,
                client_ids: Some(state.pending.iter().map(|s| s.client_id.clone()).collect()),
            })
            .await?;
        state.cancel_id = Some(cancel);
        Ok(false)
    }

    /// The prompt ends early (error or cancel): drop undelivered steers from the
    /// daemon queue so they cannot leak into a later turn, and report them.
    pub(in crate::cli::acp) async fn close_steering(&self, session: &DaemonSession) -> Result<()> {
        let mut state = session.ext.steer.lock().await;
        state.open = false;
        let pending = std::mem::take(&mut state.pending);
        if pending.is_empty() {
            return Ok(());
        }
        if let Err(error) = session
            .send(&Request::CancelSoftInterrupts {
                id: session.next_id(),
                client_ids: Some(pending.iter().map(|s| s.client_id.clone()).collect()),
            })
            .await
        {
            state.pending = pending;
            return Err(error);
        }
        for steer in &pending {
            self.write_steer_update(session, steer, "cancelled", None)
                .await?;
        }
        Ok(())
    }

    /// A queued message was cancelled before the daemon ran it: nothing to stop there.
    pub(in crate::cli::acp) async fn end_queued_cancelled(
        &self,
        session: &DaemonSession,
        rpc_id: Value,
        usage: &TurnUsage,
    ) -> Result<Value> {
        session.end_own_turn();
        self.close_steering(session).await?;
        Ok(json!({"jsonrpc":"2.0","id":rpc_id,"result":prompt_response("cancelled", usage)}))
    }
}
