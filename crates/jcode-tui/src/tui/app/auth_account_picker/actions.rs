// Purpose: Handle overlay navigation, prompt results, account commands and selected credential priority changes.
// Invariants: Separate navigation from completed actions and reject local priority changes over SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_workflow.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
use super::*;
use crossterm::event::{KeyCode, KeyModifiers};

impl App {
    pub(crate) fn handle_account_picker_command(
        &mut self,
        command: crate::tui::account_picker::AccountPickerCommand,
    ) {
        let navigation = matches!(
            &command,
            crate::tui::account_picker::AccountPickerCommand::OpenAccountCenter { .. }
                | crate::tui::account_picker::AccountPickerCommand::OpenAddReplaceFlow { .. }
        );
        let message_start = self.display_messages.len();
        let selected = Self::account_manager_action_target(&command);
        match command {
            crate::tui::account_picker::AccountPickerCommand::OpenAccountCenter {
                provider_filter,
            } => self.open_account_center(provider_filter.as_deref()),
            crate::tui::account_picker::AccountPickerCommand::OpenAddReplaceFlow {
                provider_filter,
            } => self.open_account_add_replace_flow(provider_filter.as_deref()),
            crate::tui::account_picker::AccountPickerCommand::SubmitInput(input) => {
                self.input = input;
                self.cursor_pos = self.input.len();
                crate::tui::app::input::ComposerHooks::submit_input(self);
            }
            crate::tui::account_picker::AccountPickerCommand::PromptValue {
                prompt,
                command_prefix,
                empty_value,
                status_notice,
            } => self.prompt_account_value(prompt, command_prefix, empty_value, status_notice),
            crate::tui::account_picker::AccountPickerCommand::PromptNew { provider } => {
                match provider {
                    crate::tui::account_picker::AccountProviderKind::Anthropic => {
                        self.input = "/accounts claude add".to_string();
                        self.cursor_pos = self.input.len();
                        crate::tui::app::input::ComposerHooks::submit_input(self);
                    }
                    crate::tui::account_picker::AccountProviderKind::OpenAi => {
                        self.input = "/accounts openai add".to_string();
                        self.cursor_pos = self.input.len();
                        crate::tui::app::input::ComposerHooks::submit_input(self);
                    }
                }
            }
            other => {
                if let Some(command) = crate::tui::app::auth::account_command_from_picker(&other) {
                    crate::tui::app::auth::execute_account_command_local(self, command);
                }
            }
        }
        if !navigation {
            self.finish_account_manager_action(message_start, selected);
        }
    }

    pub(crate) fn next_account_picker_action(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> anyhow::Result<Option<crate::tui::account_picker::AccountPickerCommand>> {
        use crate::tui::account_picker::OverlayAction;

        let action = {
            let Some(picker_cell) = self.account_picker_overlay.as_ref() else {
                return Ok(None);
            };
            let mut picker = picker_cell.borrow_mut();
            picker.handle_overlay_key(code, modifiers)?
        };

        match action {
            OverlayAction::Continue => Ok(None),
            OverlayAction::Close => {
                let return_scope = self.account_picker_overlay.as_ref().and_then(|picker| {
                    let picker = picker.borrow();
                    picker
                        .is_manager_subpage()
                        .then(|| picker.manager_scope())
                        .flatten()
                });
                if let Some(scope) = return_scope {
                    self.open_account_center(scope.as_deref());
                } else {
                    self.account_picker_overlay = None;
                }
                Ok(None)
            }
            OverlayAction::Execute(command) => {
                if self.account_manager_scope().is_none() {
                    self.account_picker_overlay = None;
                }
                Ok(Some(command))
            }
            OverlayAction::SubmitPrompt(value) => {
                self.submit_account_manager_prompt(value);
                Ok(None)
            }
            OverlayAction::CancelPrompt => {
                self.cancel_account_manager_prompt();
                Ok(None)
            }
        }
    }
}

impl App {
    pub(crate) fn edit_selected_account_priority(&mut self, code: KeyCode) -> Result<()> {
        if super::commands_dispatch::ssh_local_action_blocked(self, "Saving account priorities") {
            return Ok(());
        }
        let Some(key) = self.inline_interactive_state.as_ref().and_then(|picker| {
            let index = *picker.filtered.get(picker.selected)?;
            picker.entries.get(index)?.account_pool_key()
        }) else {
            self.set_status_notice("Select a credential to edit its priority");
            return Ok(());
        };
        let mut pool = crate::auth::account_pool::AccountPool::load();
        let automatic = !matches!(code, KeyCode::Char('[' | ']'));
        match code {
            KeyCode::Char('[') => pool.set_priority(&key, pool.priority(&key).saturating_sub(1)),
            KeyCode::Char(']') => pool.set_priority(&key, pool.priority(&key).saturating_add(1)),
            _ => pool.clear_priority(&key),
        }
        if let Err(error) = pool.save() {
            self.set_status_notice(format!("Could not save account priority: {error}"));
            return Ok(());
        }
        if let Some(picker) = self.inline_interactive_state.as_mut() {
            for entry in &mut picker.entries {
                if let Some(key) = entry.account_pool_key() {
                    entry.recommendation_rank = pool.priority(&key) as usize;
                }
            }
        }
        self.set_status_notice(format!(
            "{} → priority {} (auto-switch membership unchanged)",
            key,
            if automatic { "automatic" } else { "saved" },
        ));
        Ok(())
    }
}
