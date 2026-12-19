// Purpose: Handle masked remote login text, explicit import decisions and cancellation.
// Invariants: Require affirmative consent before transfer and never route callback text to chat or history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// └── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
use super::super::{App, DisplayMessage};
use super::*;

impl App {
    pub(super) fn finish_ssh_login_ui(&mut self) {
        if let Some(login) = self.remote_login.as_mut() {
            login.phase = Phase::Finished;
        }
        self.remote_login = None;
        self.inline_interactive_state = None;
        self.pending_login = None;
        self.input.clear();
        self.cursor_pos = 0;
        self.pasted_contents.clear();
        self.clear_input_undo_history();
    }

    pub(in crate::tui::app) fn cancel_ssh_login(&mut self) {
        let Some(login) = self.remote_login.as_mut() else {
            return;
        };
        if matches!(
            login.phase,
            Phase::Choosing | Phase::ImportOffer | Phase::ImportConsent
        ) {
            let importing = login.phase == Phase::ImportConsent;
            let quit = login.quit_after_cancel;
            self.finish_ssh_login_ui();
            self.should_quit |= quit;
            self.push_display_message(DisplayMessage::system(if importing {
                "SSH credential import cancelled. No local credentials were read or copied."
            } else {
                "SSH login cancelled. No authorization was started."
            }));
            self.set_status_notice("SSH login cancelled");
            return;
        }
        if login.phase == Phase::Cancelling {
            return;
        }
        login.input.clear();
        login.phase = Phase::Cancelling;
        let importing = login.operation == Some(Operation::Import);
        if let Some(task) = login.task.as_mut() {
            task.cancel();
        } else if importing {
            let quit = login.quit_after_cancel;
            self.finish_ssh_login_ui();
            self.should_quit |= quit;
            self.push_display_message(DisplayMessage::system("SSH credential import stopped locally. No transfer is running. Check remote login state before trying again."));
            self.set_status_notice("SSH credential import stopped");
            return;
        } else {
            login.run(Operation::Cancel, None);
        }
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice(if importing {
            "SSH credential import: stopping transfer. Credentials already saved cannot be undone."
        } else {
            "SSH login cancelling on remote host..."
        });
    }

    /// Secrets never enter App::input, paste placeholders, undo, history or debug snapshots.
    pub(in crate::tui::app) fn append_ssh_login_input(&mut self, text: &str) -> bool {
        let Some(login) = self.remote_login.as_mut() else {
            return false;
        };
        if login.phase == Phase::Cancelling {
            return true;
        }
        // Pasting a provider in the picker must behave like typing its filter,
        // not like submitting a different authentication action. Slash commands
        // stay in the private buffer so /cancel and /quit retain their behavior.
        if login.phase == Phase::Choosing
            && login.input.is_empty()
            && !text.trim_start().starts_with('/')
            && let Some(picker) = self.inline_interactive_state.as_mut()
        {
            if picker.filter.len().saturating_add(text.len()) <= command::INPUT_LIMIT {
                picker
                    .filter
                    .extend(text.chars().filter(|c| !c.is_control()));
                Self::apply_inline_interactive_filter(picker);
            } else {
                self.set_status_notice("Remote login filter too long. Esc clears the filter.");
            }
            return true;
        }
        if login.input.len().saturating_add(text.len()) > command::INPUT_LIMIT {
            self.set_status_notice(
                "SSH login input too long. Press Ctrl+U to clear or Esc to cancel.",
            );
            return true;
        }
        login.input.extend(text.chars().filter(|c| !c.is_control()));
        self.sync_ssh_login_input_mask();
        true
    }

    pub(super) fn sync_ssh_login_input_mask(&mut self) {
        let Some(login) = self.remote_login.as_ref() else {
            return;
        };
        self.input = if login.phase == Phase::Choosing
            && (PROVIDERS
                .iter()
                .any(|provider| provider.starts_with(&login.input))
                || matches!(login.input.as_str(), "1" | "2" | "3" | "4" | "5" | "6"))
        {
            login.input.clone()
        } else if login.input.is_empty() {
            String::new()
        } else {
            "[hidden login input]".into()
        };
        self.cursor_pos = self.input.len();
    }

    pub(super) fn submit_ssh_login_input(&mut self) {
        let Some(login) = self.remote_login.as_mut() else {
            return;
        };
        let input = std::mem::take(&mut login.input);
        self.input.clear();
        self.cursor_pos = 0;
        let input = input.trim();
        if matches!(input, "/quit" | "/exit") {
            login.quit_after_cancel = true;
            self.cancel_ssh_login();
            return;
        }
        if matches!(input, "/cancel" | "/stop" | "cancel") {
            self.cancel_ssh_login();
            return;
        }
        if matches!(login.phase, Phase::ImportOffer | Phase::ImportConsent) {
            if matches!(input, "no" | "n" | "No" | "N") {
                self.select_ssh_import_decision(false);
                return;
            }
            if !matches!(input, "yes" | "y" | "Yes" | "Y" | "confirm") {
                self.set_status_notice("Choose Yes or No with arrows and Enter, or type yes/no. No local credentials were accessed.");
                return;
            }
            if login.phase == Phase::ImportOffer {
                self.select_ssh_import_decision(true);
                return;
            }
            if tokio::runtime::Handle::try_current().is_err() {
                self.finish_ssh_login_ui();
                self.push_display_message(DisplayMessage::error(
                    "SSH credential import failed: async runtime unavailable. No local credentials were accessed.",
                ));
                return;
            }
            login.phase = Phase::Completing;
            login.run(Operation::Import, None);
            self.inline_interactive_state = None;
            self.set_status_notice("SSH credential import: copying to remote host. Esc stops the transfer but cannot undo an import already saved.");
            return;
        }
        if login.phase == Phase::Choosing {
            self.set_status_notice(
                "Choose a login or import row with arrows/filter and Enter. Esc cancels.",
            );
            return;
        }
        if login.phase != Phase::Input {
            self.set_status_notice("SSH login is working. Esc cancels.");
            return;
        }
        if input.is_empty() && login.input_kind != "complete" {
            self.set_status_notice("Paste the browser callback URL or authorization code, then press Enter. Esc cancels.");
            return;
        }
        let operation = match login.input_kind.as_str() {
            "complete" => Operation::Complete,
            "auth_code" => Operation::Code,
            "auth_code_or_callback_url"
                if !input.starts_with("http") && !input.starts_with('?') =>
            {
                Operation::Code
            }
            _ => Operation::Callback,
        };
        login.phase = Phase::Completing;
        login.run(
            operation,
            (operation != Operation::Complete).then(|| input.to_string()),
        );
        self.set_status_notice("SSH login: completing on remote host. Esc cancels.");
    }

    pub(in crate::tui::app) fn select_ssh_import_decision(&mut self, accept: bool) {
        if !crate::tui::is_ssh_remote() {
            return;
        }
        let Some(login) = self.remote_login.as_mut() else {
            return;
        };
        match login.phase {
            Phase::ImportOffer => {
                login.phase = Phase::Choosing;
                login.input.clear();
                self.input.clear();
                self.cursor_pos = 0;
                self.open_ssh_login_picker(accept);
            }
            Phase::ImportConsent => {
                if !accept {
                    self.cancel_ssh_login();
                } else {
                    login.input = "yes".into();
                    self.submit_ssh_login_input();
                }
            }
            _ => {}
        }
    }
}
