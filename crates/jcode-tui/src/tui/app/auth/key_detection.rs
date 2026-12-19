// Purpose: Resolve pasted keys by prefix or explicit provider and validate them when an async runtime is available.
// Invariants: Reject short numeric menu choices and never persist a key rejected by the provider.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-base/src/auth/api_key_login.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// └── crates/jcode-tui/src/tui/app/auth/login_input.rs
use super::*;

impl App {
    fn validate_and_save_detected_api_key(
        &mut self,
        provider: crate::provider_catalog::LoginProviderDescriptor,
        key: String,
        auto_detected: bool,
    ) {
        let provider_id = provider.id.to_string();
        let display_name = provider.display_name.to_string();
        crate::logging::event_info(
            "login_api_key_save_attempt",
            vec![
                ("provider_id", provider_id.clone()),
                ("provider", display_name.clone()),
                ("auth_method", "api_key".to_string()),
                ("auto_detected", auto_detected.to_string()),
                ("input_len", key.len().to_string()),
            ],
        );

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            match crate::auth::api_key_login::save_api_key_for_provider(provider, &key) {
                Ok(saved) => {
                    if let Some(profile) = saved.openai_compatible_profile {
                        crate::provider_catalog::apply_openai_compatible_profile_env(Some(profile));
                    }
                    let verb = if auto_detected {
                        "Detected and saved"
                    } else {
                        "Saved"
                    };
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: provider_id,
                        success: true,
                        message: format!(
                            "✓ {verb} {display_name} API key.\nUse /model to switch models."
                        ),
                    }));
                }
                Err(err) => {
                    self.push_display_message(DisplayMessage::error(format!(
                        "Failed to save {display_name} API key: {err}"
                    )));
                    self.pending_login = Some(PendingLogin::AutoApiKey);
                }
            }
            return;
        };

        self.pending_login = Some(PendingLogin::Exchanging {
            provider: provider_id.clone(),
        });
        let action_label = if auto_detected {
            format!("Detected {display_name} · verifying key...")
        } else {
            format!("Verifying {display_name} key...")
        };
        self.set_status_notice(action_label);

        handle.spawn(async move {
            let validation =
                crate::auth::api_key_login::validate_api_key_for_provider(provider, &key).await;
            match validation {
                crate::auth::api_key_login::ApiKeyValidationOutcome::Rejected { status, detail } => {
                    let detail_suffix = detail
                        .map(|d| format!(": {d}"))
                        .unwrap_or_default();
                    Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                        provider: provider_id,
                        success: false,
                        message: format!(
                            "{display_name} rejected that API key (HTTP {status}{detail_suffix}). Check the key and run /login key to try again."
                        ),
                    }));
                }
                crate::auth::api_key_login::ApiKeyValidationOutcome::Verified
                | crate::auth::api_key_login::ApiKeyValidationOutcome::Unverified { .. } => {
                    let verified = matches!(
                        validation,
                        crate::auth::api_key_login::ApiKeyValidationOutcome::Verified
                    );
                    match crate::auth::api_key_login::save_api_key_for_provider(provider, &key) {
                        Ok(saved) => {
                            if saved.provider_id == "bedrock" {
                                crate::provider::activation::select_initial_runtime_provider_key(
                                    "bedrock",
                                );
                            }
                            if let Some(profile) = saved.openai_compatible_profile {
                                crate::provider_catalog::apply_openai_compatible_profile_env(
                                    Some(profile),
                                );
                            }
                            let headline = match (auto_detected, verified) {
                                (true, true) => {
                                    format!("✓ Detected and verified {display_name} API key.")
                                }
                                (false, true) => {
                                    format!("✓ Verified and saved {display_name} API key.")
                                }
                                (true, false) => format!(
                                    "✓ Detected and saved {display_name} API key (could not verify online)."
                                ),
                                (false, false) => format!(
                                    "✓ Saved {display_name} API key (could not verify online)."
                                ),
                            };
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: provider_id,
                                success: true,
                                message: format!(
                                    "{headline}\nRefreshing models automatically. Use /model to switch."
                                ),
                            }));
                        }
                        Err(err) => {
                            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                                provider: provider_id,
                                success: false,
                                message: format!("Failed to save {display_name} API key: {err}"),
                            }));
                        }
                    }
                }
            }
        });
    }

    pub(super) fn detect_pasted_api_key(&mut self, input: &str) {
        let key = crate::provider_catalog::normalize_pasted_api_key(input);
        if key.is_empty() {
            self.push_display_message(DisplayMessage::error(
                "API key cannot be empty.".to_string(),
            ));
            self.pending_login = Some(PendingLogin::AutoApiKey);
            return;
        }
        if key.len() < 8 && key.chars().all(|c| c.is_ascii_digit()) {
            self.push_display_message(DisplayMessage::error(format!(
                        "'{}' looks like a menu selection, not an API key. Paste the API key itself, or /cancel.",
                        key
                    )));
            self.pending_login = Some(PendingLogin::AutoApiKey);
            return;
        }
        match crate::provider_catalog::detect_api_key_provider(&key) {
            crate::provider_catalog::ApiKeyDetection::Matched(provider) => {
                self.validate_and_save_detected_api_key(provider, key, true);
            }
            crate::provider_catalog::ApiKeyDetection::Ambiguous { prefix, candidates } => {
                let choices = crate::provider_catalog::format_api_key_candidates(candidates);
                self.push_display_message(DisplayMessage::system(format!(
                            "Keys starting with `{prefix}` are used by multiple providers:\n{choices}\n\nReply with a number or any provider name, or /cancel."
                        )));
                self.set_status_notice("Login: pick provider for key...");
                self.pending_login = Some(PendingLogin::ApiKeyChooseProvider { key, candidates });
            }
            crate::provider_catalog::ApiKeyDetection::Unknown => {
                self.push_display_message(DisplayMessage::system(
                            "Couldn't detect the provider from that key automatically.\nReply with the provider name (e.g. mistral, deepseek, openrouter, cerebras, bedrock), or /cancel."
                                .to_string(),
                        ));
                self.set_status_notice("Login: enter provider name...");
                self.pending_login = Some(PendingLogin::ApiKeyChooseProvider {
                    key,
                    candidates: &[],
                });
            }
        }
    }

    pub(super) fn choose_api_key_provider(
        &mut self,
        trimmed: &str,
        key: String,
        candidates: &'static [&'static str],
    ) {
        match crate::provider_catalog::resolve_api_key_provider_input(trimmed, candidates) {
            Some(provider) => {
                self.validate_and_save_detected_api_key(provider, key, false);
            }
            None => {
                let hint = if candidates.is_empty() {
                    "Enter an API-key provider name (e.g. openai-api, anthropic-api, deepseek, mistral, openrouter), or /cancel.".to_string()
                } else {
                    format!(
                        "Enter 1-{} or a provider name ({}), or /cancel.",
                        candidates.len(),
                        crate::provider_catalog::format_api_key_candidates(candidates)
                    )
                };
                self.push_display_message(DisplayMessage::error(format!(
                    "Unknown API-key provider '{trimmed}'. {hint}"
                )));
                self.pending_login = Some(PendingLogin::ApiKeyChooseProvider { key, candidates });
            }
        }
    }
}
