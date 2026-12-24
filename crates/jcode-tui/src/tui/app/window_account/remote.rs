// Purpose: Send window account commands and settle correlated pin, default and failover replies.
// Invariants: Wait for server acknowledgement and ignore overtaken requests before resuming held work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
use super::failover::{failover_set_message, failover_word};
use super::*;

impl App {
    pub(in crate::tui::app) async fn execute_window_account_command_remote(
        &mut self,
        command: AccountCommand,
        remote: &mut crate::tui::backend::RemoteConnection,
    ) -> anyhow::Result<()> {
        // Nothing changes here until the server answers the request: its
        // `SessionAccountChanged` updates the window, and the matching Done
        // or Error settles it (see `settle_account_request`).
        match command {
            AccountCommand::UseInWindow { provider_id, label } => {
                let Some(family) = account_family(&provider_id) else {
                    self.push_display_message(DisplayMessage::error(format!(
                        "Provider {provider_id} does not support multiple accounts."
                    )));
                    return Ok(());
                };
                if !crate::tui::is_ssh_remote() && !label_exists(family, &label) {
                    self.push_display_message(DisplayMessage::error(format!(
                        "No {} account named {label}.",
                        family_display(family)
                    )));
                    return Ok(());
                }
                let id = remote.set_session_account(family, Some(&label)).await?;
                self.pending_account_requests.insert(
                    id,
                    PendingAccountRequest::UseInWindow {
                        family: family.to_string(),
                        label: label.clone(),
                    },
                );
                self.set_status_notice(format!("Account: switching this window to {label}..."));
            }
            AccountCommand::SetDefault { provider_id, label } => {
                let Some(family) = account_family(&provider_id) else {
                    return Ok(());
                };
                let id = remote.set_default_account(family, &label).await?;
                self.pending_account_requests.insert(
                    id,
                    PendingAccountRequest::SetDefault {
                        family: family.to_string(),
                        label: label.clone(),
                    },
                );
                self.set_status_notice(format!("Default account: setting {label}..."));
            }
            AccountCommand::Unpin { provider_id } => {
                let families: Vec<&str> = match provider_id.as_deref().and_then(account_family) {
                    Some(family) => vec![family],
                    None => vec!["claude", "openai", CLAUDE_CODE_FAMILY],
                };
                for family in &families {
                    let id = remote.set_session_account(family, None).await?;
                    self.pending_account_requests.insert(
                        id,
                        PendingAccountRequest::Unpin {
                            family: family.to_string(),
                        },
                    );
                }
                self.set_status_notice("Account: unpinning...");
            }
            AccountCommand::Failover(AccountFailoverMode::Status) => {
                self.push_display_message(DisplayMessage::system(
                    self.render_account_failover_status(),
                ));
            }
            AccountCommand::Failover(mode) => {
                let enabled = match mode {
                    AccountFailoverMode::On => Some(true),
                    AccountFailoverMode::Off => Some(false),
                    _ => None,
                };
                let id = remote.set_account_failover(enabled).await?;
                self.pending_account_requests
                    .insert(id, PendingAccountRequest::Failover { enabled });
            }
            other => super::super::auth::execute_account_command_local(self, other),
        }
        Ok(())
    }

    /// Server answered an account request this window sent. `Ok` is the
    /// request's Done, `Err` its Error. Returns false for other request ids.
    pub(crate) fn settle_account_request(&mut self, id: u64, result: Result<(), &str>) -> bool {
        let Some(request) = self.pending_account_requests.remove(&id) else {
            return false;
        };
        if request == PendingAccountRequest::Superseded {
            return true;
        }
        let request = match request {
            PendingAccountRequest::Overtaken(inner) => {
                let applied = match &*inner {
                    PendingAccountRequest::UseInWindow { family, label } => self
                        .window_account(family)
                        .is_some_and(|w| w.pinned && w.label.as_deref() == Some(label.as_str())),
                    PendingAccountRequest::Unpin { family } => {
                        self.window_account(family).is_some_and(|w| !w.pinned)
                    }
                    _ => true,
                };
                if result.is_ok() && !applied {
                    return true;
                }
                *inner
            }
            other => other,
        };
        // Answers can arrive out of order: older requests of the same scope
        // are now stale and must not overwrite this newer result. Only a
        // success supersedes: a rejected request changed nothing, so an older
        // pending one may still succeed and must still be announced.
        if let (Ok(()), Some(scope)) = (result, request.scope()) {
            for (other_id, other) in self.pending_account_requests.iter_mut() {
                if *other_id < id && other.scope() == Some(scope) {
                    *other = PendingAccountRequest::Superseded;
                }
            }
        }
        if let Err(message) = result {
            let what = match &request {
                PendingAccountRequest::UseInWindow { label, .. } => {
                    format!("Could not switch this window to {label}")
                }
                PendingAccountRequest::SetDefault { label, .. } => {
                    format!("Could not make {label} the default account")
                }
                PendingAccountRequest::Unpin { family } => {
                    format!("Could not unpin {}", family_display(family))
                }
                PendingAccountRequest::Failover { .. } => {
                    "Could not change account failover".to_string()
                }
                PendingAccountRequest::Superseded | PendingAccountRequest::Overtaken(_) => {
                    unreachable!("handled above")
                }
            };
            self.push_display_message(DisplayMessage::error(format!("{what}: {message}")));
            self.set_status_notice("Account change failed");
            return true;
        }
        match request {
            PendingAccountRequest::UseInWindow { family, label } => {
                let default = stored_default_label(&family);
                // A server without session accounts sends no
                // SessionAccountChanged; its Done is the confirmation.
                if self.window_account_label(&family).as_deref() != Some(label.as_str())
                    || !self.window_account(&family).is_some_and(|w| w.pinned)
                {
                    self.set_window_account_from_info(&SessionAccountInfo {
                        provider: family.clone(),
                        is_default: default.as_deref() == Some(label.as_str()),
                        label: Some(label.clone()),
                        pinned: true,
                        home: None,
                    });
                }
                self.context_warning_shown = false;
                self.push_display_message(DisplayMessage::system(use_in_window_message(
                    &label,
                    default.as_deref(),
                )));
                self.set_status_notice(format!("Account: {label} (this window)"));
                self.resume_after_confirmed_account_change(Some(&family));
            }
            PendingAccountRequest::SetDefault { family, label } => {
                let window = self.window_account(&family);
                if let Some(info) = self
                    .window_accounts
                    .iter_mut()
                    .find(|i| i.provider == family)
                {
                    if info.pinned {
                        info.is_default = info.label.as_deref() == Some(label.as_str());
                    } else {
                        info.label = Some(label.clone());
                        info.is_default = true;
                    }
                }
                self.push_display_message(DisplayMessage::system(set_default_message(
                    &label,
                    window.as_ref(),
                )));
                self.set_status_notice(format!("Default account: {label}"));
                if !window.is_some_and(|info| info.pinned) {
                    self.resume_after_confirmed_account_change(Some(&family));
                }
            }
            PendingAccountRequest::Unpin { family } => {
                if self.window_account(&family).is_none_or(|w| w.pinned) {
                    let default = stored_default_label(&family);
                    self.set_window_account_from_info(&SessionAccountInfo {
                        provider: family.clone(),
                        is_default: default.is_some(),
                        label: default,
                        pinned: false,
                        home: None,
                    });
                }
                self.push_display_message(DisplayMessage::system(format!(
                    "{} in this window now follows the default account.",
                    family_display(&family)
                )));
                self.set_status_notice("Account: following default");
                self.resume_after_confirmed_account_change(Some(&family));
            }
            PendingAccountRequest::Failover { enabled } => {
                self.window_account_failover = enabled;
                self.push_display_message(DisplayMessage::system(failover_set_message(enabled)));
                self.set_status_notice(format!(
                    "Account failover: {}",
                    failover_word(self.effective_account_failover())
                ));
            }
            PendingAccountRequest::Superseded | PendingAccountRequest::Overtaken(_) => {}
        }
        true
    }
}
