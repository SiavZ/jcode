// Purpose: Interpret remote login syntax and start the chosen provider or open import confirmation.
// Invariants: Reject unsupported or malformed selections before starting a task and keep named account labels on the target.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: hex [runtime]
// ├── external: rand [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
use super::super::{App, DisplayMessage, PendingLogin};
use super::*;

impl App {
    pub(in crate::tui::app) fn start_ssh_account_login(&mut self, provider: &str, label: &str) {
        if !crate::tui::is_ssh_remote() {
            return;
        }
        if !matches!(provider, "claude" | "openai") {
            self.push_display_message(DisplayMessage::error(
                "Named SSH login is supported only for Claude and OpenAI. No login was started.",
            ));
            return;
        }
        if label.trim().is_empty() || label.chars().any(char::is_control) {
            self.push_display_message(DisplayMessage::error(
                "Invalid account label. No login was started.",
            ));
            return;
        }
        self.handle_ssh_login_with_label(&format!("/login {provider}"), Some(label));
    }

    pub(in crate::tui::app) fn handle_ssh_login_command(&mut self, input: &str) -> bool {
        self.handle_ssh_login_with_label(input, None)
    }

    fn handle_ssh_login_with_label(&mut self, input: &str, label: Option<&str>) -> bool {
        if !crate::tui::is_ssh_remote() || input.split_whitespace().next() != Some("/login") {
            return false;
        }
        if self.remote_login.is_some() {
            self.set_status_notice(
                "SSH login already in progress. Press Esc or type /cancel first.",
            );
            return true;
        }
        // An explicit login takes precedence over the startup suggestion.
        self.remote_login_onboarding.dismiss();
        let words: Vec<_> = input.split_whitespace().collect();
        let importing = words.get(1) == Some(&"--import-local");
        let provider = words.get(if importing { 2 } else { 1 }).copied();
        if importing
            && (words.len() > 3 || provider.is_some_and(|p| !matches!(p, "openai" | "claude")))
        {
            self.push_display_message(DisplayMessage::system("Use /login --import-local openai or /login --import-local claude for a one-time import of the selected local account. Confirmation is required before local credentials are read. No local credentials were accessed."));
            return true;
        }
        if !importing
            && (words.len() > 2
                || provider.is_some_and(|p| {
                    !crate::provider_catalog::tui_login_providers()
                        .iter()
                        .any(|entry| entry.id == p)
                }))
        {
            self.push_display_message(DisplayMessage::system("SSH login supports: openai, claude, gemini, antigravity, google, copilot. Use /login to choose. For an explicit one-time copy, use /login --import-local openai or /login --import-local claude. No local credentials were accessed."));
            return true;
        }
        let target = match Target::from_env() {
            Ok(target) => match label {
                Some(label) => target.with_account_label(label),
                None => target,
            },
            Err(message) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "SSH login failed: {message}"
                )));
                return true;
            }
        };
        // Clear every generic input retention surface before accepting any secret.
        self.input.clear();
        self.cursor_pos = 0;
        self.pasted_contents.clear();
        self.clear_input_undo_history();
        self.inline_interactive_state = None;
        self.pending_login = Some(PendingLogin::Remote);
        self.remote_login = Some(RemoteLogin {
            target,
            provider: String::new(),
            flow: hex::encode(rand::random::<[u8; 16]>()),
            phase: Phase::Choosing,
            input_kind: String::new(),
            input: String::new(),
            task: None,
            operation: None,
            quit_after_cancel: false,
        });
        if let Some(provider) = provider {
            self.select_ssh_login_action(provider, importing);
        } else {
            self.open_ssh_login_picker(importing);
        }
        true
    }

    pub(in crate::tui::app) fn select_ssh_login_action(&mut self, provider: &str, importing: bool) {
        // This action is never a route to local authentication, even if injected
        // into a local picker or invoked after cancellation.
        if !crate::tui::is_ssh_remote()
            || self.remote_login.is_none()
            || (importing && !matches!(provider, "openai" | "claude"))
        {
            return;
        }
        if !importing && !PROVIDERS.contains(&provider) {
            if let Some(descriptor) = crate::provider_catalog::tui_login_providers()
                .into_iter()
                .find(|entry| entry.id == provider)
            {
                let host = self
                    .remote_login
                    .as_ref()
                    .unwrap()
                    .target
                    .host()
                    .to_string();
                self.finish_ssh_login_ui();
                self.push_display_message(DisplayMessage::system(format!(
                    "{} setup on {host}\n\nThis login method is not yet supported by the native SSH login bridge. Run jcode login on that host and choose {}. No login was started on this computer and no local credentials were accessed.",
                    descriptor.display_name, descriptor.display_name
                )));
            }
            return;
        }
        self.inline_interactive_state = None;
        if let Some(task) = self.remote_login.as_mut().unwrap().task.as_mut() {
            task.cancel();
        }
        self.remote_login.as_mut().unwrap().task = None;
        if importing {
            let login = self.remote_login.as_mut().unwrap();
            login.provider = provider.into();
            login.phase = Phase::ImportConsent;
            login.operation = Some(Operation::Import);
            let host = login.target.host().to_string();
            self.push_display_message(DisplayMessage::system(format!(
                "Import your local {provider} login to {host}?\n\nThis copies usable credentials for your selected active local account, including refresh credentials, giving {host} access to that provider account. Only Jcode-managed OAuth credentials are copied.\n\nBoth machines may refresh the same tokens, causing token refresh conflicts or invalidating the other login. This is a one-time copy with no sync. Existing remote credentials will not be overwritten. No local credentials have been read or exported.\n\nChoose Yes and press Enter to copy automatically. You do not need to paste any credentials. No, Esc, Ctrl+C, or /cancel cancels without reading or copying credentials."
            )));
            self.open_ssh_import_decision(false);
        } else {
            self.start_ssh_login(provider);
        }
    }

    fn start_ssh_login(&mut self, provider: &str) {
        if tokio::runtime::Handle::try_current().is_err() {
            self.finish_ssh_login_ui();
            self.push_display_message(DisplayMessage::error(
                "SSH login failed: async runtime unavailable",
            ));
            return;
        }
        let Some(login) = self.remote_login.as_mut() else {
            return;
        };
        login.provider = provider.to_string();
        login.phase = Phase::Starting;
        login.input.clear();
        login.run(Operation::Begin, None);
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice(format!("SSH login: {provider} starting. Esc cancels."));
    }
}
