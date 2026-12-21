// Purpose: Run plan, improve and refactor operations against the current remote session.
// Invariants: Persist mode changes and queue replacement work behind cancellation when a turn is active.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
use super::*;

pub(super) async fn handle(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
) -> Result<bool> {
    if let Some(command) = app_mod::commands::parse_plan_command(trimmed) {
        if app.is_processing {
            remote.cancel_with_reason("slash_plan").await?;
        }
        if let Err(error) = remote.set_planning_mode_and_wait(true).await {
            app.push_display_message(DisplayMessage::error(error.to_string()));
            return Ok(true);
        }
        let prompt = app_mod::commands::build_plan_prompt(command.goal.as_deref());
        if app.is_processing {
            app.set_status_notice("Interrupting for /plan...");
            app.push_display_message(DisplayMessage::system(
                app_mod::commands::plan_launch_notice(command.goal.as_deref(), true),
            ));
            app.queued_messages.push(prompt);
        } else {
            app.push_display_message(DisplayMessage::system(
                app_mod::commands::plan_launch_notice(command.goal.as_deref(), false),
            ));
            let _ = begin_remote_send(app, remote, prompt, vec![], true, None, true, 0).await;
        }
        return Ok(true);
    }

    // /improve and /refactor live in loop_commands: their write failures
    // restore the draft, which only the Enter dispatcher owns.
    Ok(false)
}
