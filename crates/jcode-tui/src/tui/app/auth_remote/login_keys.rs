// Purpose: Route keys during remote login to the import choice, provider picker or masked input.
// Invariants: Paste only explicit clipboard text into login input, never smart file or image paste.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── external: arboard [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
use super::super::App;
use super::*;

use crossterm::event::{KeyCode, KeyModifiers};

impl App {
    pub(in crate::tui::app) fn handle_ssh_login_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        text: Option<&str>,
    ) -> bool {
        if self.remote_login.is_none() {
            return false;
        }
        if self
            .remote_login
            .as_ref()
            .is_some_and(|login| matches!(login.phase, Phase::ImportOffer | Phase::ImportConsent))
            && self.inline_interactive_state.is_some()
        {
            let selection = match code {
                KeyCode::Up | KeyCode::Left => Some(0),
                KeyCode::Down | KeyCode::Right => Some(1),
                KeyCode::Tab | KeyCode::BackTab => {
                    Some(1 - self.inline_interactive_state.as_ref().unwrap().selected)
                }
                _ => None,
            };
            if let Some(selection) = selection {
                self.inline_interactive_state.as_mut().unwrap().selected = selection;
                self.remote_login.as_mut().unwrap().input.clear();
                self.sync_ssh_login_input_mask();
                return true;
            }
            if code == KeyCode::Enter && self.remote_login.as_ref().unwrap().input.is_empty() {
                let accept = self.inline_interactive_state.as_ref().unwrap().selected == 0;
                self.select_ssh_import_decision(accept);
                return true;
            }
        }
        if self
            .remote_login
            .as_ref()
            .is_some_and(|login| login.phase == Phase::Choosing)
            && self.inline_interactive_state.is_some()
            && self.remote_login.as_ref().unwrap().input.is_empty()
        {
            if code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL) {
                self.cancel_ssh_login();
                return true;
            }
            if code == KeyCode::Char('v')
                && modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
            {
                if let Ok(mut clipboard) = arboard::Clipboard::new()
                    && let Ok(text) = clipboard.get_text()
                {
                    self.append_ssh_login_input(&text);
                }
                return true;
            }
            if code == KeyCode::Char('/') && modifiers.is_empty() {
                self.append_ssh_login_input("/");
                return true;
            }
            if self.handle_inline_interactive_key(code, modifiers).is_err() {
                self.set_status_notice("Remote login picker could not handle that key.");
            }
            if self.inline_interactive_state.is_none()
                && self
                    .remote_login
                    .as_ref()
                    .is_some_and(|login| login.phase == Phase::Choosing)
            {
                self.cancel_ssh_login();
            }
            return true;
        }
        match code {
            KeyCode::Esc => self.cancel_ssh_login(),
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                self.cancel_ssh_login()
            }
            KeyCode::Char('u') if modifiers.contains(KeyModifiers::CONTROL) => {
                self.remote_login.as_mut().unwrap().input.clear();
                self.sync_ssh_login_input_mask();
            }
            KeyCode::Char('v')
                if modifiers.contains(KeyModifiers::CONTROL)
                    || modifiers.contains(KeyModifiers::SUPER) =>
            {
                // Explicit text clipboard paste only. Never invoke smart file/image paste.
                if let Ok(mut clipboard) = arboard::Clipboard::new()
                    && let Ok(text) = clipboard.get_text()
                {
                    self.append_ssh_login_input(&text);
                }
            }
            KeyCode::Backspace => {
                self.remote_login.as_mut().unwrap().input.pop();
                self.sync_ssh_login_input_mask();
            }
            KeyCode::Enter => self.submit_ssh_login_input(),
            KeyCode::Char(c)
                if !modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                self.append_ssh_login_input(text.unwrap_or(&c.to_string()));
            }
            _ => {}
        }
        true
    }
}
