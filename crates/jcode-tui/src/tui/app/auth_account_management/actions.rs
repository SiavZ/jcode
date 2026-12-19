// Purpose: Apply scoped login results and route rename, removal, replacement and reauthentication requests.
// Invariants: Ignore another session’s completion and retain the selected provider and label throughout the operation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// └── crates/jcode-tui/src/tui/app/remote/login_completion.rs
use super::*;

impl App {
    /// Returns false for another window, cancelled flow, or a late callback.
    pub(in crate::tui::app) fn handle_saved_account_login_completed(
        &mut self,
        completion: crate::bus::SavedAccountLoginCompleted,
    ) -> bool {
        if completion.origin_session_id != self.saved_login_origin_session_id() {
            return false;
        }
        let matches = match self.pending_login.as_ref() {
            Some(PendingLogin::ClaudeAccount {
                verifier,
                label,
                expected_identity,
                replace,
                attempt,
                ..
            }) if completion.login.provider == "claude" => {
                label == &completion.label
                    && expected_identity == &completion.old_identity
                    && *replace == completion.replace
                    && Self::saved_login_request_id(verifier) == completion.request_id
                    && std::sync::Arc::ptr_eq(attempt, &completion.attempt)
            }
            Some(PendingLogin::OpenAiAccount {
                verifier,
                label,
                expected_identity,
                replace,
                attempt,
                ..
            }) if completion.login.provider == "openai" => {
                label == &completion.label
                    && expected_identity == &completion.old_identity
                    && *replace == completion.replace
                    && Self::saved_login_request_id(verifier) == completion.request_id
                    && std::sync::Arc::ptr_eq(attempt, &completion.attempt)
            }
            _ => false,
        };
        if !matches
            || completion
                .attempt
                .load(std::sync::atomic::Ordering::Acquire)
                == 2
        {
            return false;
        }
        if let Some((provider, method)) = self
            .pending_login
            .as_ref()
            .and_then(PendingLogin::telemetry_context)
        {
            if completion.login.success {
                crate::telemetry::record_auth_success(&provider, &method);
            } else {
                let reason = crate::auth::login_diagnostics::classify_auth_failure_message(
                    &completion.login.message,
                );
                crate::telemetry::record_auth_failed_reason(&provider, &method, reason.label());
            }
        }
        if completion.login.success && completion.replace && !self.is_remote {
            let provider_id = completion.login.provider.as_str();
            // A later replacement may have won before this event was drained.
            if Self::saved_login_snapshot(provider_id, &completion.label).ok()
                == Some((true, completion.new_identity.clone()))
            {
                let old = crate::auth::AccountPin::new(
                    &completion.label,
                    completion.old_identity.clone(),
                );
                let new = crate::auth::AccountPin::new(
                    &completion.label,
                    completion.new_identity.clone(),
                );
                if let Some(kind) = jcode_provider_core::AccountProviderKind::from_key(provider_id)
                {
                    match crate::session_accounts::migrate_pin_identity(
                        self.provider.as_ref(),
                        &mut self.session,
                        kind,
                        &old,
                        &new,
                    ) {
                        Ok(true) => {
                            if let Err(error) = self.session.save() {
                                crate::logging::warn(&format!(
                                    "Login replaced but session pins could not be saved: {error}"
                                ));
                            }
                        }
                        Ok(false) => {}
                        Err(error) => crate::logging::warn(&format!(
                            "Login replaced but session pins could not be migrated: {error}"
                        )),
                    }
                }
            }
        }
        self.pending_login = None;
        self.handle_login_completed(completion.login);
        true
    }

    pub(in crate::tui::app) fn rename_saved_account(
        &mut self,
        provider_id: &str,
        old_label: &str,
        new_label: &str,
    ) {
        let result = match provider_id {
            "claude" => crate::auth::claude::rename_account(old_label, new_label),
            "openai" => crate::auth::codex::rename_account(old_label, new_label),
            _ => Err(anyhow::anyhow!(
                "Saved account renaming is not supported for {provider_id}"
            )),
        };
        match result {
            Ok(()) => {
                crate::auth::AuthStatus::invalidate_cache();
                let new_label = new_label.trim();
                if let Some(kind) = jcode_provider_core::AccountProviderKind::from_key(provider_id)
                {
                    if let Some(pin) = self.session.account_pins.get_mut(provider_id)
                        && pin.label == old_label
                    {
                        pin.label = new_label.to_string();
                        let _ = self.provider.set_account_pin(kind, Some(pin.clone()));
                    }
                    if let Some(home) = self.session.account_failover_home.get_mut(provider_id)
                        && home.label == old_label
                    {
                        home.label = new_label.to_string();
                        self.provider
                            .set_account_failover_home(kind, Some(home.clone()));
                    }
                    for info in &mut self.window_accounts {
                        if info.provider == provider_id && info.label.as_deref() == Some(old_label)
                        {
                            info.label = Some(new_label.to_string());
                        }
                    }
                    if let Err(error) = self.session.save() {
                        crate::logging::warn(&format!(
                            "Account renamed but session metadata could not be saved: {error}"
                        ));
                    }
                }
                self.push_display_message(DisplayMessage::system(format!(
                    "Renamed {provider_id} account {old_label} to {}. Existing identity pins and the default selection are preserved.", new_label.trim()
                )));
                self.set_status_notice("Account renamed");
            }
            Err(error) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Could not rename account: {error}"
                )));
                self.set_status_notice("Account rename failed");
            }
        }
    }

    /// Start replacement only after the account manager has confirmed the action.
    pub(in crate::tui::app) fn replace_saved_account(&mut self, provider_id: &str, label: &str) {
        match Self::saved_login_snapshot(provider_id, label) {
            Ok((true, _)) => match provider_id {
                "claude" => self.start_claude_login_for_account_mode(label, true),
                "openai" => self.start_openai_login_for_account_mode(label, true),
                _ => unreachable!(),
            },
            Ok((false, _)) => self.push_display_message(DisplayMessage::error(format!(
                "No saved {provider_id} account named {label}. No credentials were replaced."
            ))),
            Err(error) => self.push_display_message(DisplayMessage::error(error)),
        }
    }

    pub(in crate::tui::app) fn reauthenticate_saved_account(
        &mut self,
        provider_id: &str,
        label: &str,
    ) {
        let result = match provider_id {
            "claude" => crate::auth::claude::list_accounts()
                .map(|accounts| accounts.iter().any(|a| a.label == label)),
            "openai" => crate::auth::codex::list_accounts()
                .map(|accounts| accounts.iter().any(|a| a.label == label)),
            _ => Err(anyhow::anyhow!(
                "Saved account reauthentication is not supported for {provider_id}"
            )),
        };
        match result {
            Ok(true) => match provider_id {
                "claude" => self.start_claude_login_for_account(label),
                "openai" => self.start_openai_login_for_account(label),
                _ => unreachable!(),
            },
            Ok(false) => self.push_display_message(DisplayMessage::error(format!(
                "No saved {provider_id} account named {label}. Open /accounts to select a saved login."
            ))),
            Err(error) => self.push_display_message(DisplayMessage::error(format!("Could not reauthenticate account: {error}"))),
        }
    }

    pub(in crate::tui::app) fn remove_account(&mut self, label: &str) {
        let name = crate::auth::account_store::provider_account_name("claude", label);
        match crate::auth::claude::remove_account(label) {
            Ok(()) => {
                self.push_display_message(DisplayMessage::system(format!(
                    "Removed Anthropic account {}.",
                    name
                )));
            }
            Err(e) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to remove account: {}",
                    e
                )));
            }
        }
    }

    pub(in crate::tui::app) fn remove_openai_account(&mut self, label: &str) {
        let name = crate::auth::account_store::provider_account_name("openai", label);
        match crate::auth::codex::remove_account(label) {
            Ok(()) => {
                self.push_display_message(DisplayMessage::system(format!(
                    "Removed OpenAI account {}.",
                    name
                )));
            }
            Err(e) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to remove OpenAI account: {}",
                    e
                )));
            }
        }
    }
}
