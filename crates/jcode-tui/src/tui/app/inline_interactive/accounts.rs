// Purpose: Apply inline account actions and the saved-account default shortcut.
// Invariants: Keep switching the current session distinct from setting a default for new windows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_account_picker_selection(
        &mut self,
        action: AccountPickerAction,
    ) {
        if (self.is_remote || crate::tui::is_ssh_remote())
            && matches!(&action, AccountPickerAction::Switch { .. })
        {
            if let AccountPickerAction::Switch { provider_id, label } = action {
                self.set_status_notice(format!(
                    "Account switch queued: {} ({})",
                    label, provider_id
                ));
                self.pending_account_picker_action =
                    Some(AccountPickerAction::Switch { provider_id, label });
            }
            return;
        }
        if super::super::commands_dispatch::ssh_local_action_blocked(
            self,
            "Local account selection",
        ) {
            return;
        }
        match action {
            action @ (AccountPickerAction::Switch { .. }
            | AccountPickerAction::SetDefault { .. }) => {
                if self.is_remote {
                    self.set_status_notice(match &action {
                        AccountPickerAction::Switch { label, .. } => {
                            format!("Account → {label} (this window)")
                        }
                        AccountPickerAction::SetDefault { label, .. } => {
                            format!("Default account → {label}")
                        }
                        _ => String::new(),
                    });
                    self.pending_account_picker_action = Some(action);
                    return;
                }
                if let Some(command) =
                    super::super::auth::account_command_from_inline_action(&action)
                {
                    self.execute_window_account_command_local(command);
                }
            }
            // Reuse the named-account form so another login is easy to identify.
            AccountPickerAction::Add { provider_id } => match provider_id.as_str() {
                "claude" => self.prompt_new_account_label(
                    crate::tui::account_picker::AccountProviderKind::Anthropic,
                ),
                "openai" => self.prompt_new_account_label(
                    crate::tui::account_picker::AccountProviderKind::OpenAi,
                ),
                _ => self.push_display_message(DisplayMessage::error(format!(
                    "Provider `{}` does not support multiple accounts.",
                    provider_id
                ))),
            },
            AccountPickerAction::Replace { provider_id, label } => match provider_id.as_str() {
                "claude" => self.start_claude_login_for_account(&label),
                "openai" => self.start_openai_login_for_account(&label),
                _ => self.push_display_message(DisplayMessage::error(format!(
                    "Provider `{}` does not support account replacement.",
                    provider_id
                ))),
            },
            AccountPickerAction::OpenCenter { provider_filter } => {
                self.open_account_center(provider_filter.as_deref())
            }
        }
    }

    pub(super) fn handle_account_default_shortcut(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        if !key_char_eq_ignore_ascii_case(code, 'd')
            || !modifiers.contains(KeyModifiers::CONTROL)
            || !self
                .inline_interactive_state
                .as_ref()
                .is_some_and(|picker| picker.kind == PickerKind::Account)
        {
            return false;
        }
        let action = self
            .inline_interactive_state
            .as_ref()
            .and_then(|picker| picker.selected_entry())
            .and_then(|entry| match &entry.action {
                PickerAction::Account(AccountPickerAction::Switch { provider_id, label })
                    if matches!(provider_id.as_str(), "claude" | "openai") =>
                {
                    Some(AccountPickerAction::SetDefault {
                        provider_id: provider_id.clone(),
                        label: label.clone(),
                    })
                }
                _ => None,
            });
        let Some(action) = action else {
            self.set_status_notice("Select a saved Claude or OpenAI login to set the default");
            return true;
        };
        if self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|picker| picker.preview)
        {
            self.input.clear();
            self.cursor_pos = 0;
        }
        self.inline_interactive_state = None;
        self.handle_account_picker_selection(action);
        true
    }
}
