// Purpose: Apply prepared completions, device progress and Muse approvals to the active login and onboarding UI.
// Invariants: Reject stale attempts before activation. Only matching Muse approvals can save credentials or clear input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_stale_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
use super::auth_muse::pending_attempt_matches;
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_login_completed(&mut self, login: LoginCompleted) {
        if let Some(login) = self.prepare_copilot_login_event(login) {
            self.handle_prepared_login_completed(login);
        }
    }

    fn extract_device_code_from_message(message: &str) -> Option<&str> {
        message
            .split("Code: ")
            .nth(1)
            .or_else(|| message.split("Your code: ").nth(1))
            .and_then(|s| s.split_whitespace().next())
    }

    /// Handle a completion already scoped by `prepare_copilot_login_event`.
    pub(in crate::tui::app) fn handle_prepared_login_completed(
        &mut self,
        mut login: LoginCompleted,
    ) {
        let cli_owns_selection = login.provider.starts_with("claude_cli#");
        if !self.accept_claude_cli_completion(&mut login) {
            return;
        }
        if let Some(request_id) = login.provider.strip_prefix("openai_device_code#") {
            if !matches!(
                self.pending_login.as_ref(),
                Some(PendingLogin::OpenAiAccount { verifier, attempt, .. })
                    if Self::saved_login_request_id(verifier) == request_id
                        && attempt.load(std::sync::atomic::Ordering::Acquire) == 0
            ) {
                return;
            }
            self.upsert_login_progress_card(
                auth_progress::OPENAI_LOGIN_TITLE,
                login.message.clone(),
            );
            if let Some(code) = Self::extract_device_code_from_message(&login.message) {
                self.set_status_notice(format!("Login: enter {} at OpenAI", code));
            }
            return;
        }
        if login.provider == "grok_build_code" {
            if !matches!(self.pending_login, Some(PendingLogin::GrokBuild)) {
                return;
            }
            self.upsert_login_progress_card(
                auth_progress::GROK_BUILD_LOGIN_TITLE,
                login.message.clone(),
            );
            if let Some(code) = Self::extract_device_code_from_message(&login.message) {
                self.set_status_notice(format!("Login: enter {} at xAI", code));
            }
            return;
        }
        if login.provider == "jcode_code" {
            self.upsert_login_progress_card(
                auth_progress::JCODE_LOGIN_TITLE,
                login.message.clone(),
            );
            self.set_status_notice("Jcode account: waiting for browser approval");
            return;
        }
        // Saved OAuth uses a correlated event. An unrelated provider's global
        // completion must not dismiss or retarget this pending attempt.
        if matches!(
            self.pending_login.as_ref(),
            Some(PendingLogin::ClaudeAccount { .. } | PendingLogin::OpenAiAccount { .. })
        ) {
            return;
        }
        // A callback may complete while the user is still typing a URL/code.
        // Never leave that authentication input armed as the next AI prompt.
        if !matches!(
            self.pending_login,
            Some(PendingLogin::MuseSubscription { .. })
        ) && self
            .pending_login
            .as_ref()
            .and_then(PendingLogin::telemetry_context)
            .is_some_and(|(provider, _)| provider == login.provider)
        {
            self.input.clear();
            self.cursor_pos = 0;
            self.pasted_contents.clear();
            self.clear_input_undo_history();
        }
        // Native Muse subscription progress (device code display): render only,
        // like copilot_code. This is pending approval, never a completed login.
        // Progress events carry the attempt id (`muse_subscription_code#<id>`)
        // and are accepted only while the same attempt is still pending and active.
        // (copilot_code keeps its dedicated handler above.)
        if let Some(attempt) = login.provider.strip_prefix("muse_subscription_code#") {
            let (is_match, is_cancelled) = match &self.pending_login {
                Some(PendingLogin::MuseSubscription {
                    attempt: pending_attempt,
                    cancelled,
                    ..
                }) if auth_muse_helpers::pending_attempt_matches(pending_attempt, attempt) => {
                    (true, cancelled.load(std::sync::atomic::Ordering::Acquire))
                }
                _ => (false, false),
            };
            if !is_match || is_cancelled {
                return;
            }
            if jcode_tui_messages::parse_collapsible_swarm_content(&login.message).is_some() {
                self.upsert_login_progress_card(
                    auth_progress::MUSE_LOGIN_TITLE,
                    login.message.clone(),
                );
            } else {
                self.push_display_message(DisplayMessage::system(login.message.clone()));
            }
            if let Some(code) = Self::extract_device_code_from_message(&login.message) {
                self.set_status_notice(format!("Login: enter {} at Meta", code));
            }
            return;
        }
        // Native Muse subscription approval: the background task placed the
        // credentials in the pending slot and never persisted. Take them here
        // on the main thread and save synchronously, but only when the event's
        // attempt id matches the currently pending attempt. Anything else
        // (cancelled, superseded, or cross-session) is ignored, and a missing
        // slot can never switch the provider.
        if self.take_muse_subscription_approval(&login) {
            return;
        }
        self.finish_account_manager_login(&login.provider, login.success, &login.message);
        crate::auth::AuthStatus::invalidate_cache();
        crate::logging::event_info(
            "login_completed",
            vec![
                ("provider", login.provider.clone()),
                ("success", login.success.to_string()),
            ],
        );
        if let Some((provider, method)) = self
            .pending_login
            .as_ref()
            .and_then(PendingLogin::telemetry_context)
        {
            if login.success {
                if !matches!(
                    self.pending_login,
                    Some(PendingLogin::MuseSubscription { .. })
                ) {
                    crate::telemetry::record_auth_success(&provider, &method);
                }
            } else {
                let reason =
                    crate::auth::login_diagnostics::classify_auth_failure_message(&login.message);
                crate::telemetry::record_auth_failed_reason(&provider, &method, reason.label());
            }
        }
        if login.success {
            let replaced_login_card = auth_progress::login_card_title_for_provider(&login.provider)
                .is_some_and(|title| {
                    let completion = if login.provider == "openai" {
                        "✓ OpenAI login complete.".to_string()
                    } else if login.message.starts_with('✓') {
                        login.message.clone()
                    } else {
                        format!("✓ {}", login.message)
                    };
                    self.finish_login_progress(title, completion)
                });
            self.recent_authenticated_provider = Some((login.provider.clone(), Instant::now()));
            // A fresh login is exactly what the credential-failure breaker is
            // waiting for: give automatic retries a fresh budget.
            self.reset_credential_failure_breaker();
            self.auth_catalog_refresh_pending = true;
            self.invalidate_model_picker_cache();
            let suppress_first_run_login_noise = self.onboarding_flow_active()
                && !auth_muse_helpers::is_device_code_progress(&login.provider);
            if !suppress_first_run_login_noise && !replaced_login_card {
                self.push_display_message(DisplayMessage::system(login.message));
            }
            self.set_status_notice(format!("Login: {} ready", login.provider));
            if Self::login_provider_is_azure(&login.provider) {
                self.activate_azure_runtime_model_after_login();
            } else {
                // Copilot login refreshes catalogs only; it never switches models.
                let preserve_model = login.provider == "copilot";
                let prefer_strongest = !cli_owns_selection
                    && !preserve_model
                    && self.onboarding_should_prefer_strongest_model();
                if prefer_strongest {
                    self.onboarding_auto_model_selection_active
                        .store(true, std::sync::atomic::Ordering::Release);
                    *self
                        .onboarding_auto_model_selection_baseline
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                        Some(self.provider.model());
                }
                // Direct OpenAI-compatible logins already launched the
                // profile-specific catalog refresh and model activation before
                // publishing LoginCompleted. The generic auth refresh still
                // needs to rebuild routes and release the picker loading state,
                // but must not race it with a second model selection.
                let profile_activation_owns_selection = if let Some(profile) =
                    crate::provider_catalog::resolve_openai_compatible_profile_selection(
                        &login.provider,
                    ) {
                    if matches!(self.pending_login, Some(PendingLogin::Exchanging { .. })) {
                        self.start_openai_compatible_post_login_activation(
                            profile.id.to_string(),
                            profile.display_name.to_string(),
                        );
                    }
                    true
                } else {
                    false
                };
                self.trigger_provider_auth_changed(
                    Some(&login.provider),
                    prefer_strongest,
                    !profile_activation_owns_selection && !cli_owns_selection && !preserve_model,
                );
            }
            // First-run onboarding: once the user has authenticated on a fresh
            // install, walk them through model selection -> continue/suggestions.
            self.maybe_begin_onboarding_flow_after_login();
        } else {
            let message = crate::auth::login_diagnostics::augment_auth_error_message(
                &login.provider,
                &login.message,
            );
            // During onboarding we route the failure to the recovery screen
            // (which explains next steps) instead of dumping a raw error message
            // and a status notice the user can miss.
            let replaced_login_card = auth_progress::login_card_title_for_provider(&login.provider)
                .is_some_and(|title| {
                    let retry = auth_progress::login_retry_command_for_provider(&login.provider);
                    self.finish_login_progress(
                        title,
                        format!("{title} failed: {message}\nRetry {retry}."),
                    )
                });
            if self.onboarding_flow_active() {
                self.onboarding_handle_login_failed(Some(message));
            } else {
                if !replaced_login_card {
                    self.push_display_message(DisplayMessage::error(message));
                }
                self.set_status_notice(format!("Login: {} failed", login.provider));
                self.onboarding_handle_login_failed(None);
            }
        }
        if !matches!(
            self.pending_login,
            Some(PendingLogin::MuseSubscription { .. })
        ) && self
            .pending_login
            .as_ref()
            .and_then(PendingLogin::telemetry_context)
            .is_some_and(|(provider, _)| provider == login.provider)
        {
            if let Some(PendingLogin::OpenAiAccount {
                device_fallback_cancelled: Some(cancelled),
                ..
            }) = &self.pending_login
            {
                cancelled.store(true, std::sync::atomic::Ordering::Release);
            }
            self.pending_login = None;
        }
    }

    /// Clear the login input that the generic same-provider cleanup in
    /// `handle_login_completed` would have cleared.
    ///
    /// That cleanup is skipped for Muse because Muse pending state is
    /// attempt-owned, so the equivalent must run here instead, and only for the
    /// attempt that actually finished. Without it, an approval arriving while
    /// the user is still typing or pasting the device code leaves that text
    /// armed, and the next Enter submits it as a model prompt.
    fn clear_muse_login_input(&mut self) {
        self.input.clear();
        self.cursor_pos = 0;
        self.pasted_contents.clear();
        self.clear_input_undo_history();
    }

    fn clear_matching_muse_pending(&mut self, attempt: &str) {
        let is_match = match &self.pending_login {
            Some(PendingLogin::MuseSubscription {
                attempt: pending_attempt,
                ..
            }) => pending_attempt_matches(pending_attempt, attempt),
            _ => false,
        };
        if is_match {
            self.pending_login = None;
            self.clear_muse_login_input();
        }
    }

    /// Attempt-scoped Muse approval handoff.
    ///
    /// The background task places approved credentials in the pending slot and
    /// never persists. This takes them on the main thread and saves synchronously,
    /// but only when the event's attempt id matches the currently pending
    /// attempt. Anything else (cancelled, superseded, or cross-session) is
    /// ignored, and a missing slot can never switch the provider.
    ///
    /// Returns true when the event was consumed (matched or rejected as stale).
    fn take_muse_subscription_approval(&mut self, login: &LoginCompleted) -> bool {
        let Some(attempt) = login
            .provider
            .strip_prefix("muse-subscription#")
            .map(str::to_string)
        else {
            return false;
        };
        let (slot, cancelled) = match &self.pending_login {
            Some(PendingLogin::MuseSubscription {
                attempt: pending_attempt,
                cancelled,
                approved,
            }) if pending_attempt_matches(pending_attempt, &attempt) => {
                if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                    return true;
                }
                (
                    std::sync::Arc::clone(approved),
                    std::sync::Arc::clone(cancelled),
                )
            }
            _ => return true,
        };

        if !login.success {
            let _ = slot.lock().map(|mut guard| guard.take());
            self.handle_login_completed(LoginCompleted {
                provider: "muse-subscription".to_string(),
                success: false,
                message: login.message.clone(),
            });
            self.clear_matching_muse_pending(&attempt);
            return true;
        }

        let credentials = match slot.lock().map(|mut guard| guard.take()) {
            Ok(credentials) => credentials,
            Err(_) => return true,
        };
        let Some(credentials) = credentials else {
            // Approved event without slot credentials: never a login.
            return true;
        };
        // Re-check the captured flag: a /cancel that raced the event (or
        // fired between the take and now) must not save.
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        match crate::auth::muse::save_credentials(&credentials) {
            Ok(()) => {
                crate::telemetry::record_auth_success("muse-subscription", "device_code");
                self.clear_matching_muse_pending(&attempt);
                Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                    provider: "muse-subscription".to_string(),
                    success: true,
                    message: "Muse subscription login complete.\n\n\
                              Muse models are now available in /model."
                        .to_string(),
                }));
            }
            Err(err) => {
                self.handle_login_completed(LoginCompleted {
                    provider: "muse-subscription".to_string(),
                    success: false,
                    message: format!("Muse subscription was approved but saving failed: {}", err),
                });
                self.clear_matching_muse_pending(&attempt);
            }
        }
        true
    }
}
