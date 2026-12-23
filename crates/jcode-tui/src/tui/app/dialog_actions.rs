// Purpose: Apply skill, question and MCP dialog actions and route replies.
// Invariants: Preserve existing composer drafts and close pending question dialogs on disconnect.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── external: crossterm [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// └── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
//! Glue between the `/mcp` and `/skills` dialogs and the app: opening them,
//! routing keys, sending `mcp` runtime commands and applying the replies.

use super::*;
use crate::tui::backend::RemoteConnection;
use crate::tui::dialog::{Dialog, DialogKey, SkillRow};

impl App {
    pub(super) fn open_skills_dialog(&mut self) {
        self.refresh_skills_snapshot();
        let working_dir = self.session.working_dir.clone();
        let rows = self
            .current_skills_snapshot()
            .list()
            .iter()
            .map(|skill| {
                let path = skill.path.to_string_lossy();
                let source = if path.contains("/plugins/") {
                    "plugin"
                } else if working_dir
                    .as_deref()
                    .is_some_and(|dir| skill.path.starts_with(dir))
                {
                    "project"
                } else {
                    "user"
                };
                SkillRow {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source: source.to_string(),
                    author_user_only: skill.disable_model_invocation,
                }
            })
            .collect();
        self.dialog = Some(Dialog::skills(rows, crate::skill_overrides::load()));
    }

    /// Route a key to the open dialog. Returns the `mcp` args to send when the
    /// key triggered a server action.
    pub(super) fn handle_dialog_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<DialogKey> {
        match self.dialog.as_mut()?.handle_key(code, modifiers) {
            DialogKey::Handled => None,
            DialogKey::Close => {
                self.close_dialog();
                None
            }
            action @ (DialogKey::Mcp(_) | DialogKey::Rewind { .. } | DialogKey::StopTask(_)) => {
                Some(action)
            }
            DialogKey::MessageAgent(session_id) => {
                if self.input.is_empty() && self.pending_images.is_empty() {
                    self.input = format!("/subagent --continue {session_id} ");
                    self.cursor_pos = self.input.len();
                    self.dialog = None;
                    self.set_status_notice("Type a message to the agent and press Enter");
                } else {
                    self.set_status_notice(
                        "Send or stash your draft before composing an agent message",
                    );
                }
                None
            }
            DialogKey::EnterAgent(session_id) => {
                self.dialog = None;
                self.enter_swarm_agent(&session_id);
                None
            }
            action @ DialogKey::AskUser { .. } => {
                if !self.dialog.as_ref().is_some_and(Dialog::is_ask_user) {
                    self.dialog = None;
                }
                Some(action)
            }
        }
    }

    /// Show `ask_user` questions, after any already open.
    pub(super) fn open_ask_user_dialog(
        &mut self,
        request_id: String,
        questions: Vec<crate::protocol::AskUserQuestion>,
    ) {
        match self.dialog.as_mut().filter(|dialog| dialog.is_ask_user()) {
            Some(dialog) => dialog.queue_ask_user(request_id, questions),
            None => self.dialog = Some(Dialog::ask_user(request_id, questions)),
        }
    }

    /// The daemon closed this request; show why when it says.
    pub(super) fn close_ask_user_request(&mut self, request_id: &str, error: Option<String>) {
        if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_ask_user())
            && dialog.ask_user_closed(request_id)
        {
            self.dialog = None;
        }
        if let Some(error) = error {
            self.push_display_message(DisplayMessage::error(error));
        }
    }

    /// Open questions belonged to the dead connection; answers cannot reach
    /// the agent, which is told that no user is available.
    pub(in crate::tui::app) fn close_ask_user_dialogs_on_disconnect(&mut self) {
        if self.dialog.as_ref().is_some_and(Dialog::is_ask_user) {
            self.dialog = None;
            self.push_display_message(DisplayMessage::system(
                "Closed the agent's questions: the connection dropped before you answered."
                    .to_string(),
            ));
        }
    }

    /// Local and disconnected clients have no daemon to run MCP actions on.
    pub(super) fn handle_dialog_key_offline(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        match self.handle_dialog_key(code, modifiers) {
            Some(DialogKey::Rewind {
                checkpoint_id,
                mode,
            }) => {
                if self.is_remote {
                    self.rewind_dialog_error(
                        "Reconnect to the server before restoring a checkpoint.".to_string(),
                    );
                } else {
                    self.rewind_ui.local_restore = Some((checkpoint_id, mode));
                }
            }
            Some(DialogKey::AskUser { .. }) => {
                self.push_display_message(DisplayMessage::error(
                    "Not connected to the jcode server, so your answers were not sent.".to_string(),
                ));
            }
            Some(DialogKey::StopTask(target)) => self.stop_task_offline(target),
            Some(DialogKey::Mcp(_)) => {
                if let Some(dialog) = self.dialog.as_mut() {
                    dialog.pending_mcp = None;
                    dialog.set_status(Some("Not connected to the jcode server".to_string()));
                }
            }
            _ => {}
        }
    }

    fn close_dialog(&mut self) {
        self.rewind_ui.list_request = None;
        self.rewind_ui.last_empty_escape = None;
        if let Some(message) = self.dialog.take().and_then(|dialog| dialog.finish()) {
            self.push_display_message(DisplayMessage::system(message).with_title("Skills"));
        }
    }

    /// Reply to an `mcp` runtime command, matching Claude Code: a reconnect
    /// closes the dialog and reports in the transcript, enable/disable returns
    /// to the server list, a plain refresh just updates the views.
    pub(super) fn apply_mcp_reply(
        &mut self,
        reply: std::result::Result<(serde_json::Value, String), String>,
    ) {
        let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_mcp()) else {
            match reply {
                Ok((_, message)) if !message.is_empty() => {
                    self.push_display_message(DisplayMessage::system(message).with_title("MCP"))
                }
                // The startup check: ask about project servers, like Claude Code.
                Ok((data, _)) => {
                    if self.dialog.is_none()
                        && let Some(server) = crate::tui::dialog::first_pending_approval(&data)
                    {
                        self.dialog = Some(Dialog::mcp_at_server(data, &server));
                    }
                }
                Err(error) => self.push_display_message(DisplayMessage::error(error)),
            }
            return;
        };
        let action = dialog.pending_mcp.take();
        match reply {
            // Claude Code reports a failed action in the transcript and closes;
            // a failed refresh stays in the dialog.
            Err(error) if action.is_some() => {
                self.dialog = None;
                self.push_display_message(DisplayMessage::error(error));
            }
            Err(error) => dialog.set_status(Some(error)),
            Ok((data, message)) => {
                let next_pending = crate::tui::dialog::first_pending_approval(&data);
                dialog.set_mcp(data);
                match action
                    .as_ref()
                    .and_then(|args| args.first())
                    .map(String::as_str)
                {
                    Some("reconnect" | "authenticate" | "clear-auth") => {
                        self.dialog = None;
                        self.push_display_message(
                            DisplayMessage::system(message).with_title("MCP"),
                        );
                    }
                    // Answered one prompt: ask about the next server, or finish.
                    Some("approve" | "approve-all" | "reject") => match next_pending {
                        Some(server) => {
                            dialog.open_server(&server);
                            self.set_status_notice(message);
                        }
                        None => {
                            self.dialog = None;
                            self.push_display_message(
                                DisplayMessage::system(message).with_title("MCP"),
                            );
                        }
                    },
                    Some(_) => {
                        dialog.pop_to_root();
                        self.set_status_notice(message);
                    }
                    None => {}
                }
            }
        }
    }
}

/// Send `/mcp [args]` to the daemon. With no args and no open dialog, opens
/// the dialog in its loading state first.
pub(super) async fn send_mcp_command(
    app: &mut App,
    remote: &mut RemoteConnection,
    args: Vec<String>,
) {
    match remote.runtime_command("mcp", args).await {
        Ok(id) => app.mcp_request_id = Some(id),
        Err(error) => {
            app.apply_mcp_reply(Err(format!("Failed to reach the jcode server: {error}")))
        }
    }
}

#[cfg(test)]
mod task_message_tests {
    use super::*;

    #[test]
    fn composing_an_agent_message_preserves_text_and_image_drafts() {
        let mut app = crate::tui::app::tests::create_test_app();
        let member =
            serde_json::from_value(serde_json::json!({"session_id":"worker","status":"running"}))
                .unwrap();
        app.dialog = Some(Dialog::tasks(crate::tui::dialog::TasksSnapshot {
            agents: vec![member],
            ..Default::default()
        }));
        app.pending_images = vec![("image/png".into(), "image data".into())];
        app.handle_dialog_key(KeyCode::Char('m'), KeyModifiers::NONE);
        assert!(app.input.is_empty());
        assert_eq!(app.pending_images.len(), 1);
        assert!(app.dialog.is_some());
        app.pending_images.clear();
        app.input = "draft".into();
        app.handle_dialog_key(KeyCode::Char('m'), KeyModifiers::NONE);
        assert_eq!(app.input, "draft");
        app.input.clear();
        app.handle_dialog_key(KeyCode::Char('m'), KeyModifiers::NONE);
        assert_eq!(app.input, "/subagent --continue worker ");
        assert!(app.dialog.is_none());
        app.pending_images = vec![("image/png".into(), "image data".into())];
        app.input.push_str("check these changes");
        app.submit_input();
        assert_eq!(app.pending_images.len(), 1);
        assert!(app.input.ends_with("check these changes"));
    }
}
