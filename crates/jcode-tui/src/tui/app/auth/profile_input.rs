// Purpose: Validate and save profile keys and optional compatible API bases, then initiate model discovery.
// Invariants: Preserve prompt metadata for retries and allow empty keys only for optional profiles.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// └── crates/jcode-tui/src/tui/app/auth/login_input.rs
use super::*;

impl App {
    pub(super) fn submit_profile_key(&mut self, pending: PendingLogin, input: &str) {
        let PendingLogin::ApiKeyProfile {
            provider_id,
            provider,
            auth_method,
            docs_url,
            env_file,
            key_name,
            default_model,
            endpoint,
            api_key_optional,
            openai_compatible_profile,
        } = pending
        else {
            self.pending_login = Some(pending);
            return;
        };
        let key = crate::provider_catalog::normalize_pasted_api_key(input);
        if key.is_empty() && !api_key_optional {
            self.push_display_message(DisplayMessage::error(
                "API key cannot be empty.".to_string(),
            ));
            self.pending_login = Some(PendingLogin::ApiKeyProfile {
                provider_id,
                provider,
                auth_method,
                docs_url,
                env_file,
                key_name,
                default_model,
                endpoint,
                api_key_optional,
                openai_compatible_profile,
            });
            return;
        }
        // Real API keys are never short digit strings. Users sometimes
        // type a menu number like `1` here, trying to select from a
        // numbered list shown earlier; silently saving that as the key
        // bricks the provider until they log in again (issue #496).
        if !key.is_empty() && key.len() < 8 && key.chars().all(|c| c.is_ascii_digit()) {
            self.push_display_message(DisplayMessage::error(format!(
                        "'{}' looks like a menu selection, not an API key. This prompt is waiting for the {} API key itself. Paste the key (see {}), or type /cancel to abort.",
                        key, provider, docs_url
                    )));
            self.pending_login = Some(PendingLogin::ApiKeyProfile {
                provider_id,
                provider,
                auth_method,
                docs_url,
                env_file,
                key_name,
                default_model,
                endpoint,
                api_key_optional,
                openai_compatible_profile,
            });
            return;
        }
        if key_name == "OPENROUTER_API_KEY" && !key.starts_with("sk-or-") {
            self.push_display_message(DisplayMessage::system(
                "OpenRouter keys typically start with sk-or-. Saving anyway...".to_string(),
            ));
        }

        let resolved_openai_compatible = openai_compatible_profile
            .map(crate::provider_catalog::resolve_openai_compatible_profile);

        // Record the key-save attempt before touching disk. This is the
        // single most important breadcrumb for issue #312 ("paste API
        // key for OpenAI-compatible/opencode silently returns to menu"):
        // it proves the input was received and which env var/file jcode
        // tried to write, without logging the key itself.
        crate::logging::event_info(
            "login_api_key_save_attempt",
            vec![
                ("provider_id", provider_id.clone()),
                ("provider", provider.clone()),
                ("auth_method", auth_method.clone()),
                ("env_var", key_name.clone()),
                ("env_file", env_file.clone()),
                ("input_len", key.len().to_string()),
                ("optional", api_key_optional.to_string()),
                (
                    "openai_compatible",
                    openai_compatible_profile.is_some().to_string(),
                ),
            ],
        );

        let save_result: anyhow::Result<()> =
            if let Some(resolved) = resolved_openai_compatible.as_ref() {
                (|| {
                    if resolved.requires_api_key {
                        crate::provider_catalog::save_env_value_to_env_file(
                            crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
                            &resolved.env_file,
                            None,
                        )?;
                        crate::provider_catalog::save_named_api_key(
                            &resolved.env_file,
                            &resolved.api_key_env,
                            key.trim(),
                        )
                    } else {
                        crate::provider_catalog::save_env_value_to_env_file(
                            crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
                            &resolved.env_file,
                            Some("1"),
                        )?;
                        if key.trim().is_empty() {
                            crate::provider_catalog::save_env_value_to_env_file(
                                &resolved.api_key_env,
                                &resolved.env_file,
                                None,
                            )
                        } else {
                            crate::provider_catalog::save_named_api_key(
                                &resolved.env_file,
                                &resolved.api_key_env,
                                key.trim(),
                            )
                        }
                    }
                })()
            } else if key_name == crate::subscription_catalog::JCODE_API_KEY_ENV {
                (|| {
                    let mut content = format!("{}={}\n", key_name, key);
                    if let Some(base) = crate::subscription_catalog::configured_api_base() {
                        content.push_str(&format!(
                            "{}={}\n",
                            crate::subscription_catalog::JCODE_API_BASE_ENV,
                            base
                        ));
                    }

                    let config_dir = crate::storage::app_config_dir()?;
                    std::fs::create_dir_all(&config_dir)?;
                    crate::platform::set_directory_permissions_owner_only(&config_dir)?;

                    let file_path = config_dir.join(&env_file);
                    std::fs::write(&file_path, content)?;
                    crate::platform::set_permissions_owner_only(&file_path)?;
                    Ok(())
                })()
            } else if key_name == crate::provider::bedrock::API_KEY_ENV {
                (|| {
                    crate::provider_catalog::save_named_api_key(&env_file, &key_name, &key)?;
                    crate::provider_catalog::save_env_value_to_env_file(
                        crate::provider::bedrock::REGION_ENV,
                        &env_file,
                        Some("us-east-2"),
                    )
                })()
            } else {
                crate::provider_catalog::save_named_api_key(&env_file, &key_name, &key)
            };

        match save_result {
            Ok(()) => {
                crate::auth::AuthStatus::invalidate_cache();
                crate::logging::event_info(
                    "login_api_key_saved",
                    vec![
                        ("provider_id", provider_id.clone()),
                        ("provider", provider.clone()),
                        ("env_var", key_name.clone()),
                        ("env_file", env_file.clone()),
                        (
                            "openai_compatible",
                            openai_compatible_profile.is_some().to_string(),
                        ),
                    ],
                );
                if key_name == crate::provider::bedrock::API_KEY_ENV {
                    crate::provider::activation::select_initial_runtime_provider_key("bedrock");
                    if let Some(default_model) = default_model.as_deref() {
                        crate::env::set_var("JCODE_BEDROCK_MODEL", default_model);
                    }
                }

                if let Some(profile) = openai_compatible_profile {
                    crate::provider_catalog::apply_openai_compatible_profile_env(Some(profile));
                    self.start_openai_compatible_post_login_activation(
                        profile.id.to_string(),
                        provider.clone(),
                    );
                }

                let effective_default_model = resolved_openai_compatible
                    .as_ref()
                    .and_then(|resolved| resolved.default_model.as_deref())
                    .or(default_model.as_deref());
                let model_hint = effective_default_model
                    .map(|m| format!("\nSuggested default model: {}", m))
                    .unwrap_or_default();
                let guidance = if key_name == crate::subscription_catalog::JCODE_API_KEY_ENV {
                    format!(
                        "Use /login jcode to access curated models via your router. If the model list looks stale, run /refresh-model-list.\nDocs: {}",
                        docs_url
                    )
                } else if let Some(resolved) = resolved_openai_compatible.as_ref() {
                    if resolved.requires_api_key {
                        "Fetching models now. Jcode will switch to an accessible model returned by the live catalog and show the catalog diff when discovery finishes. If the model list looks stale, run /refresh-model-list.".to_string()
                    } else {
                        format!(
                            "Local endpoint configured at {}. Fetching models now; Jcode will switch to an accessible model returned by the live catalog and show the catalog diff when discovery finishes. If the model list looks stale, run /refresh-model-list.",
                            endpoint.as_deref().unwrap_or(resolved.api_base.as_str()),
                        )
                    }
                } else if key_name == crate::provider::bedrock::API_KEY_ENV {
                    "You can now use /model to switch to Bedrock models. TUI onboarding saved region us-east-2; for a different region, run jcode login --provider bedrock from a terminal.".to_string()
                } else if key_name == "OPENROUTER_API_KEY" {
                    "Refreshing models automatically. Use /model to switch to OpenRouter models."
                        .to_string()
                } else {
                    "Refreshing models automatically. Use /model to pick a model.".to_string()
                };
                let saved_label = if let Some(resolved) = resolved_openai_compatible.as_ref() {
                    if resolved.requires_api_key {
                        format!("✓ {} API key saved", provider)
                    } else if key.trim().is_empty() {
                        format!("✓ {} local endpoint saved", provider)
                    } else {
                        format!("✓ {} local endpoint and API key saved", provider)
                    }
                } else {
                    format!("✓ {} API key saved", provider)
                };
                Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                    provider: provider.clone(),
                    success: true,
                    message: format!("{}.\n{}{}", saved_label, guidance, model_hint),
                }));
            }
            Err(e) => {
                let reason =
                    crate::auth::login_diagnostics::classify_auth_failure_message(&e.to_string());
                crate::logging::event_error(
                    "login_api_key_save_failed",
                    vec![
                        ("provider_id", provider_id.clone()),
                        ("provider", provider.clone()),
                        ("env_var", key_name.clone()),
                        ("env_file", env_file.clone()),
                        ("reason", reason.label().to_string()),
                        ("error", e.to_string()),
                    ],
                );
                crate::telemetry::record_auth_failed_reason(
                    &provider_id,
                    &auth_method,
                    reason.label(),
                );
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to save {} key: {}",
                    provider, e
                )));
                self.pending_login = Some(PendingLogin::ApiKeyProfile {
                    provider_id,
                    provider,
                    auth_method,
                    docs_url,
                    env_file,
                    key_name,
                    default_model,
                    endpoint,
                    api_key_optional,
                    openai_compatible_profile,
                });
            }
        }
    }

    pub(super) fn submit_compatible_base(
        &mut self,
        input: &str,
        profile: crate::provider_catalog::OpenAiCompatibleProfile,
    ) {
        let api_base = input.trim();
        if !api_base.is_empty() {
            let normalized = match crate::provider_catalog::normalize_api_base(api_base) {
                Some(value) => value,
                None => {
                    self.push_display_message(DisplayMessage::error(
                                "OpenAI-compatible API base must be https://..., or http:// with a localhost/.local name or a bare IP address."
                                    .to_string(),
                            ));
                    self.pending_login = Some(PendingLogin::OpenAiCompatibleApiBase { profile });
                    return;
                }
            };
            if let Err(err) = crate::provider_catalog::save_env_value_to_env_file(
                "JCODE_OPENAI_COMPAT_API_BASE",
                crate::provider_catalog::OPENAI_COMPAT_PROFILE.env_file,
                Some(&normalized),
            ) {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to save OpenAI-compatible API base: {}",
                    err
                )));
                self.pending_login = Some(PendingLogin::OpenAiCompatibleApiBase { profile });
                return;
            }
        }
        self.start_openai_compatible_key_login(profile);
    }
}
