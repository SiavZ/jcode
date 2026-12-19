// Purpose: Send shared context, direct, channel, broadcast and cross-swarm messages through the server and read shared context.
// Invariants: Every message body passes tldr validation and a plain message without a target requires the server to reject rather than broadcast.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/messaging.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// └── external: anyhow [runtime]
use super::*;

fn non_blank(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

fn cross_swarm_confirmation(swarm: &str, to_session: Option<&str>, message: &str) -> String {
    match to_session {
        Some(target) => format!("Cross-swarm DM sent to {target} in swarm '{swarm}': {message}"),
        None => format!("Cross-swarm DM sent to the coordinator of swarm '{swarm}': {message}"),
    }
}

pub(super) async fn share(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let key = params
        .key
        .ok_or_else(|| anyhow::anyhow!("'key' is required for share action"))?;
    let value = params
        .value
        .ok_or_else(|| anyhow::anyhow!("'value' is required for share action"))?;

    let request = Request::CommShare {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        key: key.clone(),
        value: value.clone(),
        append: params.action == "share_append",
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            let verb = if params.action == "share_append" {
                "Appended shared context"
            } else {
                "Shared with other agents"
            };
            Ok(ToolOutput::new(format!("{}: {} = {}", verb, key, value)))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to share: {}", e)),
    }
}

pub(super) async fn read(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let request = Request::CommRead {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        key: params.key.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommContext { entries, .. }) => Ok(format_context_entries(&entries)),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No shared context found."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to read shared context: {}", e)),
    }
}

pub(super) async fn message(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    // `message` is the general-purpose send: it routes by the fields
    // provided. With `to_session` it acts as a DM, with `channel` it
    // posts to that channel, and with neither it broadcasts to the
    // sender's spawned subtree (whole swarm only for the coordinator).
    let message = params
        .message
        .ok_or_else(|| anyhow::anyhow!("'message' is required for message action"))?;
    let tldr = validate_swarm_tldr(params.tldr.as_deref(), &message, "this message")
        .map_err(|e| anyhow::anyhow!(e))?;
    let to_session = params.to_session.clone();
    let channel = params.channel.clone();
    let to_swarm = non_blank(params.to_swarm.clone());

    let request = Request::CommMessage {
        id: REQUEST_ID,
        from_session: ctx.session_id.clone(),
        message: message.clone(),
        to_session: to_session.clone(),
        channel: channel.clone(),
        wake: params.wake,
        delivery: params.delivery,
        tldr,
        to_swarm: to_swarm.clone(),
        // A worker that forgets `to_session` gets an error rather
        // than broadcasting; the coordinator may still message all.
        require_target: true,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            if let Some(swarm) = to_swarm {
                return Ok(ToolOutput::new(cross_swarm_confirmation(
                    &swarm,
                    to_session.as_deref(),
                    &message,
                )));
            }
            let confirmation = match (to_session, channel) {
                (Some(target), _) => {
                    format!("Direct message sent to {}: {}", target, message)
                }
                (None, Some(channel)) => {
                    format!("Channel message sent to #{}: {}", channel, message)
                }
                (None, None) => {
                    format!("Broadcast sent to your spawned subtree: {}", message)
                }
            };
            Ok(ToolOutput::new(confirmation))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to send message: {}", e)),
    }
}

pub(super) async fn broadcast(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    // `broadcast` targets the sender's spawned subtree (the swarm
    // coordinator reaches the whole swarm). Any `to_session`/
    // `channel` is intentionally ignored so the action stays an
    // unambiguous group send; use `message`/`dm`/`channel` to target.
    // Prefer DMs; group sends are for rare
    // coordination moments, not routine status updates.
    let message = params
        .message
        .ok_or_else(|| anyhow::anyhow!("'message' is required for broadcast action"))?;
    let tldr = validate_swarm_tldr(params.tldr.as_deref(), &message, "this broadcast")
        .map_err(|e| anyhow::anyhow!(e))?;

    let request = Request::CommMessage {
        id: REQUEST_ID,
        from_session: ctx.session_id.clone(),
        message: message.clone(),
        to_session: None,
        channel: None,
        wake: params.wake,
        delivery: params.delivery,
        tldr,
        to_swarm: None,
        require_target: false,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Broadcast sent to your spawned subtree: {}",
                message
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to broadcast message: {}", e)),
    }
}

pub(super) async fn dm(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let message = params
        .message
        .ok_or_else(|| anyhow::anyhow!("'message' is required for dm action"))?;
    let tldr = validate_swarm_tldr(params.tldr.as_deref(), &message, "this DM")
        .map_err(|e| anyhow::anyhow!(e))?;
    let to_swarm = non_blank(params.to_swarm.clone());
    if to_swarm.is_none() && params.to_session.is_none() {
        return Err(anyhow::anyhow!(
            "'to_session' (or 'target_session') is required for dm action, or pass 'to_swarm' to DM another swarm's coordinator"
        ));
    }
    let to_session = params.to_session.clone();

    let request = Request::CommMessage {
        id: REQUEST_ID,
        from_session: ctx.session_id.clone(),
        message: message.clone(),
        to_session: to_session.clone(),
        channel: None,
        delivery: params.delivery,
        wake: params.wake,
        tldr,
        to_swarm: to_swarm.clone(),
        require_target: false,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            if let Some(swarm) = to_swarm {
                return Ok(ToolOutput::new(cross_swarm_confirmation(
                    &swarm,
                    to_session.as_deref(),
                    &message,
                )));
            }
            let to_session = to_session.unwrap_or_default();
            Ok(ToolOutput::new(format!(
                "Direct message sent to {}: {}",
                to_session, message
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to send DM: {}", e)),
    }
}

pub(super) async fn channel(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let message = params
        .message
        .ok_or_else(|| anyhow::anyhow!("'message' is required for channel action"))?;
    let tldr = validate_swarm_tldr(params.tldr.as_deref(), &message, "this channel message")
        .map_err(|e| anyhow::anyhow!(e))?;
    let channel = params
        .channel
        .ok_or_else(|| anyhow::anyhow!("'channel' is required for channel action"))?;

    let request = Request::CommMessage {
        id: REQUEST_ID,
        from_session: ctx.session_id.clone(),
        message: message.clone(),
        to_session: None,
        channel: Some(channel.clone()),
        delivery: params.delivery,
        wake: params.wake,
        tldr,
        to_swarm: None,
        require_target: false,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Channel message sent to #{}: {}",
                channel, message
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to send channel message: {}", e)),
    }
}
