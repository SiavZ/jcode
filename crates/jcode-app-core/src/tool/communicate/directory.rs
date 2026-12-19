// Purpose: Run swarm list, swarm label, channel membership, subscription and model catalog actions over the server socket.
// Invariants: Required channel or label input is checked before sending and a nonmatching success reply yields a fallback message rather than an error.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/directory.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-base/src/protocol.rs
// └── external: anyhow [runtime]
use super::*;

pub(super) async fn list(ctx: ToolContext) -> Result<ToolOutput> {
    let request = Request::CommList {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommMembers { members, .. }) => Ok(format_members(&ctx, &members)),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No agents found."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list agents: {}", e)),
    }
}

pub(super) async fn list_swarms(ctx: ToolContext) -> Result<ToolOutput> {
    let request = Request::CommListSwarms {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
    };
    match send_request(request).await {
        Ok(ServerEvent::CommSwarms { swarms, .. }) => {
            Ok(ToolOutput::new(format_swarm_directory(&swarms)))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No swarms found."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list swarms: {}", e)),
    }
}

pub(super) async fn set_swarm_label(
    ctx: ToolContext,
    params: CommunicateInput,
) -> Result<ToolOutput> {
    let label = params
        .label
        .clone()
        .or_else(|| params.value.clone())
        .ok_or_else(|| {
            anyhow::anyhow!("'label' is required for set_swarm_label (empty string clears it)")
        })?;
    let request = Request::CommSetSwarmLabel {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        label: label.clone(),
    };
    match send_request(request).await {
        Ok(ServerEvent::CommSwarms { swarms, .. }) => {
            let applied = swarms
                .iter()
                .find(|swarm| swarm.is_own)
                .and_then(|swarm| swarm.label.clone());
            let head = match applied {
                Some(label) => format!("Your swarm is now labeled '{label}'.\n\n"),
                None => "Your swarm label was cleared.\n\n".to_string(),
            };
            Ok(ToolOutput::new(format!(
                "{head}{}",
                format_swarm_directory(&swarms)
            )))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!("Swarm label set to '{label}'.")))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to set swarm label: {}", e)),
    }
}

pub(super) async fn list_channels(ctx: ToolContext) -> Result<ToolOutput> {
    let request = Request::CommListChannels {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommChannels { channels, .. }) => Ok(format_channels(&channels)),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No channels found."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list channels: {}", e)),
    }
}

pub(super) async fn channel_members(
    ctx: ToolContext,
    params: CommunicateInput,
) -> Result<ToolOutput> {
    let channel = params
        .channel
        .ok_or_else(|| anyhow::anyhow!("'channel' is required for channel_members action"))?;
    let request = Request::CommChannelMembers {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        channel: channel.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommMembers { members, .. }) => {
            let mut output = format!("Members subscribed to #{}:\n\n", channel);
            if members.is_empty() {
                output.push_str("  (none)\n");
            } else {
                for member in members {
                    let name = member.friendly_name.unwrap_or(member.session_id);
                    let status = member.status.unwrap_or_else(|| "unknown".to_string());
                    output.push_str(&format!("  {} ({})\n", name, status));
                }
            }
            Ok(ToolOutput::new(output))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No channel members found."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list channel members: {}", e)),
    }
}

pub(super) async fn list_models(ctx: ToolContext) -> Result<ToolOutput> {
    let request = Request::CommListModels {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
    };
    match send_request(request).await {
        Ok(ServerEvent::CommListModelsResponse {
            current_model,
            configured_swarm_model,
            model_routes,
            ..
        }) => Ok(ToolOutput::new(format_swarm_model_list(
            current_model.as_deref(),
            configured_swarm_model.as_deref(),
            &model_routes,
        ))),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No model catalog returned."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list models: {}", e)),
    }
}

pub(super) async fn subscribe_channel(
    ctx: ToolContext,
    params: CommunicateInput,
) -> Result<ToolOutput> {
    let channel = params
        .channel
        .ok_or_else(|| anyhow::anyhow!("'channel' is required for subscribe_channel action"))?;

    let request = Request::CommSubscribeChannel {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        channel: channel.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!("Subscribed to #{}", channel)))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to subscribe: {}", e)),
    }
}

pub(super) async fn unsubscribe_channel(
    ctx: ToolContext,
    params: CommunicateInput,
) -> Result<ToolOutput> {
    let channel = params
        .channel
        .ok_or_else(|| anyhow::anyhow!("'channel' is required for unsubscribe_channel action"))?;

    let request = Request::CommUnsubscribeChannel {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        channel: channel.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!("Unsubscribed from #{}", channel)))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to unsubscribe: {}", e)),
    }
}
