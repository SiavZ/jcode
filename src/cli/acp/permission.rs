//! Purpose: Ask the ACP client to approve gated tool calls with `session/request_permission`.
//! Invariants: Every daemon approval request gets one answer; cancellation and unknown outcomes reject.
//! A turn this client is not driving, or a failed client request, defers to the session's own policy.
//! Requests go through `client_requests`, which also carries ask_user forms.
use super::*;

pub(super) const ALLOW_ONCE: &str = "allow_once";
pub(super) const ALLOW_ALWAYS: &str = "allow_always";
pub(super) const REJECT_ONCE: &str = "reject_once";

impl AcpRuntime {
    /// Answer the daemon's `tool_approval` by asking the client, unless the
    /// user already allowed this tool for the session. Runs beside the event
    /// reader, so parallel tool calls can wait for answers together.
    /// Defers when no prompt of ours is running (nobody is there to ask) or
    /// the client's handler fails, so the session's own policy decides.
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
            // `None`: defer to the session's own policy.
            let allow = if always {
                Some(true)
            } else if !session.drives_running_turn() {
                crate::logging::info(&format!(
                    "ACP: {tool_name} approval in a turn this client is not driving; deferring"
                ));
                None
            } else {
                let params =
                    permission_request(&session.session_id, &tool_call_id, &tool_name, &input);
                match runtime
                    .request_client(&session, "session/request_permission", params)
                    .await
                {
                    Err(error) => {
                        crate::logging::warn(&format!(
                            "ACP permission request failed, deferring to the session's policy: {error:#}"
                        ));
                        None
                    }
                    Ok(response) => Some(match response.as_ref().and_then(selected_option) {
                        Some(ALLOW_ALWAYS) => {
                            session
                                .always_allowed
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(tool_name);
                            true
                        }
                        Some(ALLOW_ONCE) => true,
                        _ => false,
                    }),
                }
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
/// never asks a client that has nobody to show the request to.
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
