//! Purpose: Ask the ACP client to approve gated tool calls with `session/request_permission`.
//! Invariants: Every daemon approval request gets one answer; cancellation and unknown outcomes reject.
//! A turn this client is not driving, or a failed client request, defers to the session's own policy,
//! except a turn the daemon starts between prompts for a T3 client, which T3 takes (`wake_relay`).
//! Once T3 was asked and could not answer, the call never runs unasked.
//! Requests go through `client_requests`, which also carries ask_user forms.
use super::*;

/// How long an approval in a daemon-started turn waits for the T3 prompt
/// that takes it before it is decided without one.
pub(super) const ADOPT_WAIT: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 1_500 } else { 30_000 });

pub(super) const ALLOW_ONCE: &str = "allow_once";
pub(super) const ALLOW_ALWAYS: &str = "allow_always";
pub(super) const REJECT_ONCE: &str = "reject_once";

impl AcpRuntime {
    /// Answer the daemon's `tool_approval` by asking the client, unless the
    /// user already allowed this tool for the session. Runs beside the event
    /// reader, so parallel tool calls can wait for answers together.
    /// Defers when no prompt of ours is running (nobody is there to ask) or
    /// the client's handler fails, so the session's own policy decides.
    /// Between prompts a client with post-settle continuation is still asked
    /// in a turn the daemon started, on the root session: T3 with
    /// `wakeOnDetachedRequest` for jcode opens a run for the request and asks.
    /// An older T3 fails it, whatever its mode, unless a continuation run is
    /// open, so the approval is held with a wake and asked in the wake prompt,
    /// or rejected when no wake can be posted.
    pub(super) fn answer_tool_approval(
        &self,
        session: Arc<DaemonSession>,
        request_id: String,
        tool_call_id: String,
        tool_name: String,
        input: Value,
    ) {
        let runtime = self.clone();
        tokio::spawn(async move {
            let always = session
                .always_allowed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&tool_name);
            let ask = || runtime.ask_permission(&session, &tool_call_id, &tool_name, &input);
            // `None`: defer to the session's own policy.
            let allow = if always {
                Some(true)
            } else if session.drives_running_turn() {
                ask().await.map_err(|error| crate::logging::warn(&format!(
                    "ACP permission request failed, deferring to the session's policy: {error:#}"
                ))).ok()
            } else if !session.prompt_running.load(Ordering::SeqCst)
                && !session.peer_turn.load(Ordering::SeqCst)
                && runtime.ext_enabled(jcode_ext::BACKGROUND_TASKS)
            {
                match ask().await {
                    Ok(allow) => Some(allow),
                    Err(error) => {
                        crate::logging::info(&format!(
                            "ACP: T3 has no run to show the {tool_name} approval in: {error:#}"
                        ));
                        let held = ServerEvent::ToolApproval {
                            request_id: request_id.clone(),
                            tool_call_id: tool_call_id.clone(),
                            tool_name: tool_name.clone(),
                            input: input.clone(),
                        };
                        if runtime.hold_approval_for_wake(&session, held).await {
                            return;
                        }
                        crate::logging::warn(&format!(
                            "ACP: no wake could carry the {tool_name} approval to T3; rejecting it"
                        ));
                        Some(false)
                    }
                }
            } else {
                crate::logging::info(&format!(
                    "ACP: {tool_name} approval in a turn this client is not driving; deferring"
                ));
                None
            };
            let answer = Request::ToolApprovalResponse {
                id: session.next_id(),
                request_id,
                allow: allow == Some(true),
                defer: allow.is_none(),
            };
            runtime.answer_daemon(&session, answer).await;
        });
    }

    /// One `session/request_permission`: whether the user allowed the call.
    async fn ask_permission(
        &self,
        session: &DaemonSession,
        tool_call_id: &str,
        tool_name: &str,
        input: &Value,
    ) -> Result<bool> {
        let params = permission_request(&session.session_id, tool_call_id, tool_name, input);
        let response = self
            .request_client(session, "session/request_permission", params)
            .await?;
        Ok(match response.as_ref().and_then(selected_option) {
            Some(ALLOW_ALWAYS) => {
                session
                    .always_allowed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(tool_name.to_owned());
                true
            }
            Some(ALLOW_ONCE) => true,
            _ => false,
        })
    }

    /// Whether this session's approvals stay routed to us between prompts: a
    /// turn the daemon starts then is shown in T3 (by post-settle continuation
    /// or the wake relay), which answers its approvals.
    pub(super) fn routes_idle_approvals(&self) -> bool {
        self.wake_poster.is_some() || self.ext_enabled(jcode_ext::BACKGROUND_TASKS)
    }
}

/// Route this session's tool approvals to us, or stop. Returns the daemon's
/// planning mode; an older daemon without approvals reports normal mode.
/// Attaching leaves the route off: only a running prompt of ours turns it on.
pub(super) async fn set_tool_approval(session: &DaemonSession, enabled: bool) -> bool {
    let id = session.next_id();
    let reply =
        match session
            .send(&Request::SetToolApproval { id, enabled })
            .await
        {
            // An older daemon rejects the unknown request with id 0.
            Ok(()) => control::wait(session, id, |event| {
                matches!(event, ServerEvent::ToolApprovalState { id: reply, .. } if *reply == id)
                    || matches!(event, ServerEvent::Error { id: 0, .. })
            })
            .await,
            Err(error) => Err(error),
        };
    match reply {
        Ok(ServerEvent::ToolApprovalState { planning_mode, .. }) => planning_mode,
        other => {
            crate::logging::warn(&format!(
                "ACP: daemon does not route tool approvals: {other:?}"
            ));
            false
        }
    }
}

/// The option the user picked from a `session/request_permission` result.
fn selected_option(result: &Value) -> Option<&str> {
    let outcome = result.get("outcome")?;
    (outcome.get("outcome")?.as_str()? == "selected")
        .then(|| outcome.get("optionId")?.as_str())
        .flatten()
}

pub(super) fn permission_request(
    session_id: &str,
    tool_call_id: &str,
    tool_name: &str,
    input: &Value,
) -> Value {
    // Claude Code's own tools are capitalized (`Bash`, `Edit`).
    let kind = tool_kind(&tool_name.to_ascii_lowercase());
    let locations: Vec<Value> = ["file_path", "path", "notebook_path"]
        .iter()
        .filter_map(|key| input.get(*key)?.as_str())
        .map(|path| json!({"path": path}))
        .collect();
    json!({
        "sessionId": session_id,
        "toolCall": {
            "toolCallId": tool_call_id,
            "title": tool_name,
            "kind": kind,
            "status": "pending",
            "rawInput": input,
            "locations": locations,
        },
        "options": [
            {"optionId": ALLOW_ONCE, "name": "Allow", "kind": ALLOW_ONCE},
            {"optionId": ALLOW_ALWAYS, "name": "Always allow in this session", "kind": ALLOW_ALWAYS},
            {"optionId": REJECT_ONCE, "name": "Reject", "kind": REJECT_ONCE},
        ],
    })
}

/// Route approvals to us for the length of one prompt, without waiting for
/// the reply (the event readers ignore it). Between prompts the daemon
/// decides by the session's own policy, as if no client were attached, and
/// never asks a client that has nobody to show the request to, unless
/// `routes_idle_approvals` keeps the route on.
pub(super) async fn route_approvals_for_prompt(session: &DaemonSession, enabled: bool) {
    // Id 0 takes no request id, so the reply and ack match nothing pending.
    let request = Request::SetToolApproval { id: 0, enabled };
    if let Err(error) = session.send(&request).await {
        crate::logging::warn(&format!(
            "ACP: could not {} tool approvals for session {}: {error:#}",
            if enabled { "route" } else { "stop routing" },
            session.session_id
        ));
    }
}
