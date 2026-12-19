// Purpose: Route cancellation, pasted callbacks, method choices and key entry to the pending login.
// Invariants: Keep login text out of chat and retain an attempt that has already claimed its save.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_antigravity_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_workflow.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_claude_cli_input(&mut self, pending: PendingLogin) {
        let ready = match &pending {
            PendingLogin::ClaudeCli { flow, .. } => match flow.result() {
                Ok(Some(completed)) => Some(LoginCompleted {
                    provider: format!("claude_cli#{}", flow.attempt),
                    success: completed.is_some(),
                    message: "Claude Code sign-in command completed.".into(),
                }),
                Ok(None) => None,
                Err(error) => Some(LoginCompleted {
                    provider: format!("claude_cli#{}", flow.attempt),
                    success: false,
                    message: error.to_string(),
                }),
            },
            _ => None,
        };
        self.pending_login = Some(pending);
        if let Some(login) = ready {
            self.handle_login_completed(login);
        } else {
            self.set_status_notice("Complete sign-in in the terminal; /cancel stops waiting");
        }
    }

    pub(in crate::tui::app) fn handle_login_input(&mut self, pending: PendingLogin, input: String) {
        let trimmed = input.trim();
        if trimmed == "/cancel" {
            self.cancel_claude_cli_selection(&pending);
            if !pending.cancel_saved_attempt() {
                self.pending_login = Some(pending);
                self.set_status_notice("Login is already saving; waiting for completion");
                return;
            }
            pending.cancel_copilot();
            if let PendingLogin::MuseSubscription {
                cancelled,
                approved,
                ..
            } = &pending
            {
                cancelled.store(true, std::sync::atomic::Ordering::Release);
                match approved.lock() {
                    Ok(mut slot) => *slot = None,
                    Err(error) => {
                        crate::logging::warn(&format!("Cancelled login slot lock failed: {error}"))
                    }
                }
            }
            if let PendingLogin::OpenAiAccount {
                device_fallback_cancelled: Some(cancelled),
                ..
            } = &pending
            {
                cancelled.store(true, std::sync::atomic::Ordering::Release);
            }
            self.pending_login = None;
            if let Some((provider, method)) = pending.telemetry_context() {
                crate::telemetry::record_auth_cancelled(&provider, &method);
            }
            let replaced =
                auth_progress::login_card_title_for_pending(&pending).is_some_and(|title| {
                    self.finish_login_progress(title, format!("{title} cancelled."))
                });
            if !replaced {
                self.push_display_message(DisplayMessage::system("Login cancelled.".to_string()));
            }
            self.set_status_notice("Login cancelled");
            return;
        }

        if trimmed.is_empty()
            && !matches!(
                &pending,
                PendingLogin::ApiKeyProfile {
                    api_key_optional: true,
                    ..
                }
            )
        {
            if matches!(pending, PendingLogin::ClaudeMethodChoice) {
                if crate::auth::claude::prefer_claude_code_cli_login() {
                    self.start_claude_code_cli_login();
                } else {
                    self.start_jcode_claude_login();
                }
                return;
            }
            let help = match &pending {
                PendingLogin::AutoImportSelection { .. } => {
                    "Auto import is waiting for your selection. Reply with a to approve all, 1,3 to approve specific sources, or /cancel to abort.".to_string()
                }
                PendingLogin::AutoApiKey => {
                    "Paste an API key below, or type /cancel to abort.".to_string()
                }
                PendingLogin::ApiKeyChooseProvider { .. } => {
                    "Reply with a provider number or name (for example: openai-api, deepseek, mistral), or /cancel.".to_string()
                }
                PendingLogin::ApiKeyProfile { .. } | PendingLogin::CursorApiKey => {
                    "Paste your API key below, or type /cancel to abort.".to_string()
                }
                _ => "Login still in progress. Complete it in your browser, or paste the callback URL / authorization code here. Type /cancel to abort.".to_string(),
            };
            self.push_display_message(DisplayMessage::system(help));
            self.pending_login = Some(pending);
            return;
        }

        match &pending {
            PendingLogin::OpenAiAccount { .. } | PendingLogin::Antigravity { .. }
                if !looks_like_oauth_callback_input(trimmed) =>
            {
                self.push_display_message(DisplayMessage::system(
                    "Still waiting for the browser callback. Paste the full callback URL or query string if you want to finish manually, or keep waiting for the automatic redirect.".to_string(),
                ));
                self.pending_login = Some(pending);
                return;
            }
            _ => {}
        }

        // Keep the attempt available for cancellation and completion correlation
        // while a manually pasted callback is being exchanged.
        if matches!(
            &pending,
            PendingLogin::ClaudeAccount { .. } | PendingLogin::OpenAiAccount { .. }
        ) {
            self.pending_login = Some(pending.clone());
        }
        match pending {
            pending @ PendingLogin::ClaudeCli { .. } => self.handle_claude_cli_input(pending),
            PendingLogin::Exchanging { provider } => {
                self.set_status_notice("Login only: exchanging credentials, input not sent to AI");
                self.pending_login = Some(PendingLogin::Exchanging { provider });
            }
            PendingLogin::Remote => {
                // SSH input must never fall through to laptop credential handlers.
                self.append_ssh_login_input(&input);
            }
            PendingLogin::ClaudeMethodChoice => match trimmed.to_ascii_lowercase().as_str() {
                "1" | "jcode" | "oauth" => self.start_jcode_claude_login(),
                "2" | "cli" | "claude-code" => self.start_claude_code_cli_login(),
                _ => {
                    self.push_display_message(DisplayMessage::system(
                        "Choose 1 for Jcode OAuth or 2 for Claude Code CLI, or /cancel."
                            .to_string(),
                    ));
                    self.pending_login = Some(PendingLogin::ClaudeMethodChoice);
                }
            },
            PendingLogin::ClaudeAccount {
                verifier,
                label,
                expected_existing,
                expected_identity,
                replace,
                attempt,
                redirect_uri,
            } => {
                self.pending_login = Some(PendingLogin::Exchanging {
                    provider: "claude".to_string(),
                });
                self.set_status_notice(format!("Login [{}]: exchanging...", label));
                let input_owned = input.clone();
                let label_clone = label.clone();
                let mut completion = self.saved_login_completion(
                    "claude",
                    &label,
                    &verifier,
                    expected_identity.clone(),
                    replace,
                    attempt,
                );
                if Self::begin_saved_login_exchange(&mut completion).is_err() {
                    return;
                }
                tokio::spawn(async move {
                    let result = Self::claude_token_exchange(
                        verifier,
                        input_owned,
                        &label_clone,
                        redirect_uri,
                        (expected_existing, expected_identity),
                        &mut completion,
                    )
                    .await;
                    Self::publish_saved_login_completion(completion, result);
                });
                self.update_login_progress_exchange(
                    auth_progress::CLAUDE_LOGIN_TITLE,
                    Some(&label),
                );
            }
            PendingLogin::OpenAiAccount {
                verifier,
                label,
                expected_existing,
                expected_identity,
                replace,
                attempt,
                expected_state,
                redirect_uri,
                device_fallback_cancelled,
            } => {
                if let Some(cancelled) = device_fallback_cancelled {
                    cancelled.store(true, std::sync::atomic::Ordering::Release);
                }
                self.pending_login = Some(PendingLogin::Exchanging {
                    provider: "openai".to_string(),
                });
                self.set_status_notice(format!("Login [{}]: exchanging...", label));
                let input_owned = input.clone();
                let label_clone = label.clone();
                let mut completion = self.saved_login_completion(
                    "openai",
                    &label,
                    &verifier,
                    expected_identity.clone(),
                    replace,
                    attempt,
                );
                if Self::begin_saved_login_exchange(&mut completion).is_err() {
                    return;
                }
                tokio::spawn(async move {
                    let result = Self::openai_token_exchange(
                        verifier,
                        input_owned,
                        Some(label_clone.clone()),
                        Some(expected_state),
                        &redirect_uri,
                        (expected_existing, expected_identity),
                        &mut completion,
                    )
                    .await;
                    Self::publish_saved_login_completion(completion, result);
                });
                self.update_openai_login_exchange(&label);
            }
            PendingLogin::Gemini {
                verifier,
                expected_state,
                redirect_uri,
            } => {
                self.pending_login = Some(PendingLogin::Exchanging {
                    provider: "gemini".to_string(),
                });
                self.set_status_notice("Login: exchanging...");
                let input_owned = input.clone();
                tokio::spawn(async move {
                    match crate::auth::gemini::exchange_callback_input(
                        &verifier,
                        input_owned.trim(),
                        expected_state.as_deref(),
                        &redirect_uri,
                    )
                    .await
                    {
                        Ok(tokens) => {
                            let msg = if let Some(email) = tokens.email {
                                format!("Successfully logged in to Gemini! (account: {})", email)
                            } else {
                                "Successfully logged in to Gemini!".to_string()
                            };
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: "gemini".to_string(),
                                success: true,
                                message: msg,
                            }));
                        }
                        Err(e) => {
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: "gemini".to_string(),
                                success: false,
                                message: format!("Gemini login failed: {}", e),
                            }));
                        }
                    }
                });
                self.update_login_progress_exchange(auth_progress::GEMINI_LOGIN_TITLE, None);
            }
            PendingLogin::AntigravityCli { input: tx } => self.submit_agy_code(&tx, &input),
            PendingLogin::Antigravity {
                verifier,
                expected_state,
                redirect_uri,
            } => {
                self.pending_login = Some(PendingLogin::Exchanging {
                    provider: "antigravity".to_string(),
                });
                self.set_status_notice("Login: exchanging...");
                let input_owned = input.clone();
                tokio::spawn(async move {
                    match Self::antigravity_token_exchange(
                        verifier,
                        input_owned,
                        Some(expected_state),
                        redirect_uri,
                    )
                    .await
                    {
                        Ok(msg) => {
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: "antigravity".to_string(),
                                success: true,
                                message: msg,
                            }));
                        }
                        Err(e) => {
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: "antigravity".to_string(),
                                success: false,
                                message: format!("Antigravity login failed: {}", e),
                            }));
                        }
                    }
                });
                self.update_login_progress_exchange(auth_progress::ANTIGRAVITY_LOGIN_TITLE, None);
            }

            PendingLogin::AutoApiKey => self.detect_pasted_api_key(&input),
            PendingLogin::ApiKeyChooseProvider { key, candidates } => {
                self.choose_api_key_provider(trimmed, key, candidates)
            }
            profile @ PendingLogin::ApiKeyProfile { .. } => {
                self.submit_profile_key(profile, &input)
            }
            PendingLogin::OpenAiCompatibleApiBase { profile } => {
                self.submit_compatible_base(&input, profile)
            }
            PendingLogin::AzureEndpoint => self.submit_azure_endpoint(&input),
            PendingLogin::AzureModel { endpoint } => self.submit_azure_model(&input, endpoint),
            PendingLogin::AzureAuthChoice { endpoint, model } => {
                self.submit_azure_auth(&input, endpoint, model)
            }
            PendingLogin::AzureApiKey { endpoint, model } => {
                self.submit_azure_key(&input, endpoint, model)
            }
            PendingLogin::CursorApiKey => {
                let key = input.trim().to_string();
                if key.is_empty() {
                    self.push_display_message(DisplayMessage::error(
                        "API key cannot be empty.".to_string(),
                    ));
                    self.pending_login = Some(PendingLogin::CursorApiKey);
                    return;
                }

                match crate::auth::cursor::save_api_key(&key) {
                    Ok(()) => {
                        crate::auth::AuthStatus::invalidate_cache();
                        Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                            provider: "cursor".to_string(),
                            success: true,
                            message: format!(
                                "Cursor API key saved.\n\n\
                                 Stored at {}.\n\
                                 jcode will use it with the native Cursor HTTPS transport.",
                                crate::storage::app_config_dir()
                                    .expect("config directory resolved while saving Cursor API key")
                                    .join("cursor.env")
                                    .display()
                            ),
                        }));
                    }
                    Err(e) => {
                        let reason = crate::auth::login_diagnostics::classify_auth_failure_message(
                            &e.to_string(),
                        );
                        crate::telemetry::record_auth_failed_reason(
                            "cursor",
                            "api_key",
                            reason.label(),
                        );
                        self.push_display_message(DisplayMessage::error(format!(
                            "Failed to save Cursor API key: {}",
                            e
                        )));
                        self.pending_login = Some(PendingLogin::CursorApiKey);
                    }
                }
            }
            PendingLogin::Copilot { .. } => {
                self.push_display_message(DisplayMessage::system(
                    "Copilot login is waiting for browser authorization.\n\
                     Complete the login in your browser, or type /cancel to abort."
                        .to_string(),
                ));
                self.pending_login = Some(pending);
            }
            PendingLogin::MuseSubscription { .. } => {
                self.push_display_message(DisplayMessage::system(
                    "Muse subscription login is waiting for browser authorization.\n\
                     Complete the login in your browser, or type /cancel to abort."
                        .to_string(),
                ));
                self.pending_login = Some(pending);
            }
            PendingLogin::GrokBuild => {
                self.push_display_message(DisplayMessage::system(
                    "Grok Build login is waiting for browser authorization. Complete the xAI login in your browser, or type /cancel to dismiss."
                        .to_string(),
                ));
                self.pending_login = Some(PendingLogin::GrokBuild);
            }

            PendingLogin::AutoImportSelection { candidates } => {
                self.submit_external_import(&input, candidates)
            }
        }
    }
}
