// Purpose: Consume remote authentication replies, show callback instructions and refresh the attached daemon after success.
// Invariants: Keep import errors separate from OAuth retry and never publish a local login for a remote account.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend_auth.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// └── crates/jcode-tui/src/tui/app/remote/tick.rs
use super::super::{App, DisplayMessage};
use super::command::Reply;
use super::*;

impl App {
    pub(in crate::tui::app) async fn poll_ssh_login(
        &mut self,
        remote: &mut crate::tui::backend::RemoteConnection,
    ) -> bool {
        let Some(login) = self.remote_login.as_mut() else {
            return false;
        };
        let Some(task) = login.task.as_mut() else {
            return false;
        };
        let reply = match task.reply.try_recv() {
            Ok(reply) => reply,
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return false,
            Err(_) => Err("Remote login task stopped"),
        };
        login.task = None;
        let provider = login.provider.clone();
        let quit_after_cancel = login.quit_after_cancel;
        let importing = login.operation == Some(Operation::Import);
        if login.operation == Some(Operation::Status) {
            match reply {
                Ok(Reply::Status { providers }) => {
                    self.update_ssh_login_picker_status(Some(&providers))
                }
                _ => self.update_ssh_login_picker_status(None),
            }
            return true;
        }
        match reply {
            // A status reply cannot complete an OAuth flow or an import.
            Ok(Reply::Status { .. }) => {
                self.set_status_notice(
                    "Unexpected remote login response. Cancel and retry /login.",
                );
            }
            Ok(Reply::Pending {
                auth_url,
                input_kind,
                user_code,
            }) => {
                if login.phase == Phase::Cancelling {
                    login.run(Operation::Cancel, None);
                    return true;
                }
                login.phase = Phase::Input;
                login.input_kind = input_kind.clone();
                let opened = Self::open_auth_browser(&auth_url);
                let host = crate::tui::ssh_remote_host().unwrap_or_else(|| "remote host".into());
                let instructions = if input_kind == "complete" {
                    format!(
                        "Enter code {} in your browser, then press Enter here to continue.",
                        user_code.as_deref().unwrap_or("shown by your provider")
                    )
                } else {
                    "After approval, paste the full callback URL or authorization code here and press Enter. If localhost refuses the browser connection, copy that URL from the address bar. Input is hidden and never sent to chat.".into()
                };
                self.push_display_message(DisplayMessage::system(format!(
                    "SSH login: {provider} on {host}\n\n{auth_url}\n\n{}\n{instructions}\nEsc or /cancel cancels. Credentials stay on {host}.",
                    if opened { "Opened authorization in your browser." } else { "Open the URL above in your browser." },
                )));
                self.set_status_notice(
                    "SSH login: waiting for browser approval. Paste completion here. Esc cancels.",
                );
            }
            Ok(Reply::Authenticated { .. } | Reply::Imported) => {
                let validation_warning = matches!(
                    reply,
                    Ok(Reply::Authenticated {
                        validation_warning: true
                    })
                );
                self.finish_ssh_login_ui();
                self.should_quit |= quit_after_cancel;
                self.recent_authenticated_provider =
                    Some((provider.clone(), std::time::Instant::now()));
                self.reset_credential_failure_breaker();
                self.invalidate_model_picker_cache();
                // The CLI notifies its daemon too. Notify this exact attached daemon and ask it
                // for fresh catalog data, never call local AuthStatus or provider activation.
                let refreshed = remote
                    .notify_auth_changed_event(Some(&provider), None, false)
                    .await
                    .is_ok();
                let catalog_requested = remote.request_model_catalog().await.is_ok();
                self.push_display_message(DisplayMessage::system(format!(
                    "SSH login: {provider} {} on the remote host.{}",
                    if importing {
                        "imported"
                    } else {
                        "authenticated"
                    },
                    if refreshed && catalog_requested {
                        " Refreshing remote provider and model state."
                    } else {
                        " Reconnect to refresh remote provider and model state."
                    }
                )));
                self.set_status_notice(format!(
                    "SSH login: {provider} {}",
                    if importing {
                        "imported"
                    } else {
                        "authenticated"
                    }
                ));
                if validation_warning {
                    self.push_display_message(DisplayMessage::system("Remote credentials were saved, but post-login validation did not complete successfully. Use /model to choose a remote model and retry. Do not paste the authorization code again."));
                }
            }
            Ok(Reply::Cancelled) => {
                self.finish_ssh_login_ui();
                self.should_quit |= quit_after_cancel;
                self.push_display_message(DisplayMessage::system(
                    "SSH login cancelled. Pending authorization was removed on the remote host. Previously issued credentials are not revoked, and an already-running token exchange may still finish.",
                ));
                self.set_status_notice("SSH login cancelled");
            }
            Err(message) => {
                if importing {
                    let cancelled = login.phase == Phase::Cancelling;
                    self.finish_ssh_login_ui();
                    self.should_quit |= quit_after_cancel;
                    self.push_display_message(DisplayMessage::error(if cancelled {
                        "SSH credential import stopped locally. The remote host may already have saved the credentials. Cancellation does not remove imported credentials. Check remote login state before trying again.".to_string()
                    } else {
                        format!("SSH credential import failed: {message}\nThe remote outcome may be unconfirmed. Check remote login state before trying again. No automatic retry or sync is performed.")
                    }));
                    self.set_status_notice(if cancelled {
                        "SSH credential import stopped"
                    } else {
                        "SSH credential import failed"
                    });
                    return true;
                }
                if login.phase == Phase::Cancelling {
                    // Esc can race a result already queued by a finished task. In
                    // that case the task never receives its cancellation signal.
                    if login.operation != Some(Operation::Cancel) {
                        login.run(Operation::Cancel, None);
                        return true;
                    }
                    self.finish_ssh_login_ui();
                    self.should_quit |= quit_after_cancel;
                    self.push_display_message(DisplayMessage::error("SSH login cancelled locally, but remote cleanup could not be confirmed. The pending authorization expires automatically. No local credentials were changed."));
                } else {
                    // Preserve the scoped flow so invalid callback input can be retried or cancelled.
                    login.phase = Phase::Input;
                    self.push_display_message(DisplayMessage::error(format!("SSH login failed: {message}\nPaste a fresh completion to retry, or /cancel and /login to restart.")));
                }
                self.set_status_notice("SSH login failed");
            }
        }
        true
    }
}
