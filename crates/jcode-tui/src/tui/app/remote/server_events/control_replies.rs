// Purpose: Settle usage reset, account, agent profile and MCP requests owned by this window.
// Invariants: Consume only matched identifiers so unrelated terminal events can reach turn handling.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/app/window_account/remote.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
//! Settle only this window's usage, account, profile and MCP control replies.
use super::*;
pub(super) fn handle(app: &mut App, event: &ServerEvent) -> bool {
    if let ServerEvent::Done { id } = event
        && app.usage_reset.invalidate_requests.remove(id).is_some()
    {
        app.usage_reset.refresh_usage = true;
        return true;
    }

    if let ServerEvent::Error { id, message, .. } = event
        && app.usage_reset.invalidate_requests.remove(id).is_some()
    {
        app.push_display_message(DisplayMessage::error(format!(
            "Reset result is unchanged, but the daemon usage cache could not be refreshed: {message}. Reconnect to refresh daemon state."
        )));
        return true;
    }

    // Replies to this window's account requests (/accounts switch, default,
    // unpin, failover). Only these settle the change the user asked for.
    match event {
        ServerEvent::Done { id } if app.settle_account_request(*id, Ok(())) => return true,
        ServerEvent::Error { id, message, .. }
            if app.settle_account_request(*id, Err(message.as_str())) =>
        {
            return true;
        }
        _ => {}
    }

    // Replies to `/mcp` (dialog refresh or reconnect/enable/disable).
    match event {
        ServerEvent::RuntimeCommandResult {
            id, command, data, ..
        } if command == "agent" && app.agent_profile_picker_request_id == Some(*id) => {
            app.agent_profile_picker_request_id = None;
            app.agent_profile_request_ids.remove(id);
            app.apply_agent_profile_list(data);
            return true;
        }
        ServerEvent::Error { id, message, .. }
            if app.handle_agent_profile_list_error(*id, message) =>
        {
            return true;
        }
        ServerEvent::RuntimeCommandResult {
            id,
            command,
            message,
            ..
        } if command == "agent" && app.settle_agent_profile_apply(*id, None) => {
            app.push_display_message(
                DisplayMessage::system(message.clone()).with_title("Agent profile"),
            );
            return true;
        }
        ServerEvent::Error { id, message, .. }
            if app.settle_agent_profile_apply(*id, Some(message)) =>
        {
            return true;
        }
        ServerEvent::RuntimeCommandResult { id, message, .. }
            if app.agent_profile_request_ids.remove(id) =>
        {
            app.push_display_message(
                DisplayMessage::system(message.clone()).with_title("Agent profile"),
            );
            return true;
        }
        ServerEvent::Error { id, message, .. } if app.agent_profile_request_ids.remove(id) => {
            app.push_display_message(DisplayMessage::error(message.clone()));
            return true;
        }
        ServerEvent::RuntimeCommandResult {
            id, data, message, ..
        } if app.mcp_request_id == Some(*id) => {
            app.mcp_request_id = None;
            app.apply_mcp_reply(Ok((data.clone(), message.clone())));
            return true;
        }
        ServerEvent::Error { id, message, .. } if app.mcp_request_id == Some(*id) => {
            app.mcp_request_id = None;
            app.apply_mcp_reply(Err(message.clone()));
            return true;
        }
        _ => {}
    }

    false
}
