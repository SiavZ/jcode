// Purpose: Run account prechecks, prepare compatible inputs and select a viable completion route.
// Invariants: A bound account cannot silently spend another credential. Preserve stream-start errors and record activity for accepted requests.
// Outbound module/file tree:
// crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/image_clamp.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/request.rs
// └── crates/jcode-base/src/provider/tests/account_failover.rs
use super::*;

impl MultiProvider {
    pub(super) async fn complete_with_failover(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        mode: CompletionMode<'_>,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.bind_auto_account_for_request(self.active_provider())?;
        self.spawn_anthropic_catalog_refresh_if_needed();
        self.spawn_openai_catalog_refresh_if_needed();

        // Provider capabilities are authoritative at this request chokepoint.
        // Keep images in persisted history, but replace them in the ephemeral
        // request snapshot when the selected model/provider is text-only (#755).
        let video_messages = crate::message::video::for_provider(messages, self)?;
        let messages = video_messages.as_ref();
        let filtered_messages =
            image_clamp::filter_unsupported_outbound_images(messages, self.supports_image_input());
        let messages: &[Message] = filtered_messages.as_deref().unwrap_or(messages);

        // Downscale any images whose pixel dimensions exceed provider per-image
        // limits before they reach the wire. Resuming a session with >20 large
        // screenshots otherwise trips Anthropic's many-image 2000px cap and the
        // whole turn is rejected (#381). Only clones when a clamp is required.
        let clamped_messages = image_clamp::clamp_outbound_images(messages);
        let messages: &[Message] = clamped_messages.as_deref().unwrap_or(messages);

        // Deferred definitions are only meaningful to providers with native
        // deferred loading. Never let them reach a provider that would send
        // them as ordinary eager tools (which would also defeat the point).
        let eager_tools;
        let tools: &[ToolDefinition] =
            if !self.supports_deferred_tools() && tools.iter().any(|tool| tool.defer_loading) {
                eager_tools = ToolDefinition::eager(tools);
                &eager_tools
            } else {
                tools
            };

        let active = self.active_provider();
        // Saved account requests remain session-local. Only configured pool
        // members may propose another exact account after a startup failure.
        if let Some(bound_label) = self.selected_account_for_provider(active) {
            let key = Self::provider_key(active);
            let exists = self.saved_account_binding_exists(active, &bound_label)?;
            if !exists {
                anyhow::bail!(
                    "Saved account '{}' no longer exists. Select an account with /model.",
                    crate::auth::account_store::provider_account_name(key, &bound_label)
                );
            }
            self.revalidate_marked_openai_account(active, Some(&bound_label))
                .await;
            if let Some(reason) =
                models::provider_unavailability_detail_for_account_label(key, Some(&bound_label))
                    .or_else(|| self.session_account_exhausted(active))
                    .or_else(|| {
                        account_failover::multi_account_provider_kind(active)
                            .filter(|kind| {
                                crate::usage::request_account_exhausted(*kind, &bound_label)
                            })
                            .map(|_| "OAuth usage exhausted".to_string())
                    })
                && !self
                    .try_auto_banked_reset(active, &reason, messages, tools, mode)
                    .await?
            {
                self.try_same_provider_account_failover(
                    active,
                    messages,
                    tools,
                    mode,
                    &reason,
                    &mut Vec::new(),
                )
                .await?;
                anyhow::bail!(
                    "{} ({}) is unavailable: {}",
                    Self::provider_label(active),
                    crate::auth::account_store::provider_account_name(key, &bound_label),
                    reason
                );
            }
            let attempt_started = Instant::now();
            let attempt = self
                .complete_with_auto_reset(active, messages, tools, mode, resume_session_id)
                .await;
            match attempt {
                Ok(stream) => {
                    models::clear_provider_unavailability_after_request(
                        key,
                        Some(&bound_label),
                        attempt_started,
                    );
                    return Ok(stream);
                }
                Err(err) => {
                    if parse_failover_prompt_message(&err.to_string()).is_some() {
                        return Err(err);
                    }
                    let decision = Self::classify_failover_error(&err);
                    if decision.should_failover() {
                        let reason = Self::summarize_error(&err);
                        if decision.should_mark_provider_unavailable() {
                            models::record_provider_unavailable_for_account_label(
                                key,
                                Some(&bound_label),
                                &reason,
                            );
                        }
                        self.try_same_provider_account_failover(
                            active,
                            messages,
                            tools,
                            mode,
                            &reason,
                            &mut Vec::new(),
                        )
                        .await?;
                    }
                    return Err(err);
                }
            }
        }
        let sequence = Self::fallback_sequence(active);
        let mut notes: Vec<String> = Vec::new();
        let mut failover_reason: Option<String> = None;
        let mut active_runtime_missing = false;
        let (estimated_input_chars, estimated_input_tokens) =
            Self::estimate_request_input(messages, tools, mode);

        for candidate in sequence {
            let label = Self::provider_label(candidate);
            let key = &self.provider_runtime_cooldown_key(candidate);

            if candidate != active {
                // Account rotation may have exhausted the pool since the first
                // error. Render guidance from current cooldowns, never from an
                // annotation captured before alternate logins were attempted.
                let reason = failover_reason
                    .clone()
                    .unwrap_or_else(|| "provider unavailable".to_string());
                let reason = if self.provider_uses_oauth_accounts(active) {
                    maybe_annotate_limit_summary(active, reason)
                } else {
                    reason
                };
                if let Some(prompt) = self.cross_provider_pool_prompt(
                    active,
                    candidate,
                    reason,
                    estimated_input_chars,
                    estimated_input_tokens,
                ) {
                    return Err(anyhow::anyhow!(prompt.to_error_message()));
                }
                continue;
            }

            if !self.provider_is_configured(candidate) {
                // Only the reconciled slot check establishes a missing runtime.
                // Keep looking for an approved route before suggesting login.
                active_runtime_missing = true;
                crate::logging::warn(&format!(
                    "Failover{}: skipping active provider {} (not configured)",
                    mode.log_suffix(),
                    label
                ));
                continue;
            }

            let cached_unavailability = provider_unavailability_detail_for_account(key);
            if let Some(reason) = cached_unavailability
                .clone()
                .or_else(|| self.provider_precheck_unavailable_reason(candidate))
                && !self
                    .try_auto_banked_reset(candidate, &reason, messages, tools, mode)
                    .await?
            {
                let note = format!("{}: {}", label, reason);
                if candidate == active {
                    crate::logging::warn(&format!(
                        "Failover{}: skipping active provider {} - {}",
                        mode.log_suffix(),
                        label,
                        reason
                    ));
                    failover_reason = Some(reason.clone());
                }
                notes.push(note);
                if cached_unavailability.is_none() {
                    record_provider_unavailable_for_account(key, &reason);
                }
                if candidate == active
                    && let Some(stream) = self
                        .try_same_provider_account_failover(
                            candidate, messages, tools, mode, &reason, &mut notes,
                        )
                        .await?
                {
                    return Ok(stream);
                }
                continue;
            }

            let attempt_started = Instant::now();
            let attempt = self
                .complete_candidate_with_credit_failover(
                    candidate,
                    active,
                    messages,
                    tools,
                    mode,
                    resume_session_id,
                )
                .await;
            if let Err(error) = &attempt
                && parse_failover_prompt_message(&error.to_string()).is_some()
            {
                return attempt;
            }

            match attempt {
                Ok(stream) => {
                    models::clear_provider_unavailability_after_request(key, None, attempt_started);
                    self.record_provider_activity(candidate);
                    if candidate != active {
                        self.set_active_provider(candidate);
                        let from_label = Self::provider_label(active);
                        let to_label = Self::provider_label(candidate);
                        crate::logging::info(&format!(
                            "{}: switched from {} to {}",
                            mode.switch_log_prefix(),
                            from_label,
                            to_label
                        ));
                        self.startup_notices
                            .write()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(format!(
                                "⚡ Auto-fallback: {} unavailable, switched to {}",
                                from_label, to_label
                            ));
                    }
                    return Ok(stream);
                }
                Err(err) => {
                    if parse_failover_prompt_message(&err.to_string()).is_some() {
                        return Err(err);
                    }
                    let summary = Self::summarize_error(&err);
                    let display_summary = if self.provider_uses_oauth_accounts(candidate) {
                        maybe_annotate_limit_summary(candidate, summary.clone())
                    } else {
                        summary.clone()
                    };
                    let decision = Self::classify_failover_error(&err);
                    crate::logging::info(&format!(
                        "Provider {} failed{}: {} (failover={} decision={})",
                        label,
                        mode.log_suffix(),
                        display_summary,
                        decision.should_failover(),
                        decision.as_str()
                    ));
                    notes.push(format!("{}: {}", label, display_summary));
                    if decision.should_failover() {
                        if decision.should_mark_provider_unavailable() {
                            record_provider_unavailable_for_account(key, &summary);
                        }
                        if candidate == active
                            && decision.should_mark_provider_unavailable()
                            && let Some(stream) = self
                                .try_same_provider_account_failover(
                                    candidate, messages, tools, mode, &summary, &mut notes,
                                )
                                .await?
                        {
                            return Ok(stream);
                        }
                        if candidate == active {
                            failover_reason = Some(summary);
                        }
                    } else {
                        return Err(err);
                    }
                }
            }
        }

        if active_runtime_missing {
            return Err(Self::missing_provider_error());
        }
        Err(self.no_provider_available_error(&notes))
    }

    /// Record which login/credential just served a request in the
    /// cross-provider activity ledger (drives `/usage` recency sorting).
    /// Spawned off-thread: the ledger does file IO and a request was already
    /// accepted, so this must never block or fail the completion path.
    pub(super) fn record_provider_activity(&self, provider: ActiveProvider) {
        let source_key = self.activity_source_key(provider);
        tokio::task::spawn_blocking(move || {
            crate::provider_activity::record_use(&source_key);
        });
    }

    /// Ledger source key for the credential `provider` will use right now.
    /// Mirrors `active_resolved_credential` for the dual-auth providers and
    /// the runtime profile resolution for the OpenRouter slot, but resolves
    /// against the *passed* provider so failover candidates attribute
    /// correctly even before `set_active_provider` runs.
    pub(super) fn activity_source_key(&self, provider: ActiveProvider) -> String {
        match provider {
            ActiveProvider::Claude => {
                let uses_api_key = self
                    .anthropic_provider()
                    .map(|anthropic| match anthropic.credential_mode() {
                        anthropic::AnthropicCredentialMode::ApiKey => true,
                        anthropic::AnthropicCredentialMode::OAuth => false,
                        anthropic::AnthropicCredentialMode::Auto => {
                            crate::auth::claude::load_credentials().is_err()
                        }
                    })
                    .unwrap_or(false);
                if uses_api_key {
                    "claude:api-key".to_string()
                } else {
                    let label = self
                        .resolved_account_label(AccountProviderKind::Claude)
                        .or_else(crate::auth::claude::active_account_label)
                        .unwrap_or_else(|| "default".to_string());
                    format!("claude:oauth:{}", label)
                }
            }
            ActiveProvider::OpenAI => {
                let uses_api_key = self
                    .openai_provider()
                    .map(|openai| match openai.credential_mode() {
                        openai::OpenAICredentialMode::ApiKey => true,
                        openai::OpenAICredentialMode::OAuth => false,
                        openai::OpenAICredentialMode::Auto => {
                            crate::auth::codex::load_oauth_credentials().is_err()
                        }
                    })
                    .unwrap_or(false);
                if uses_api_key {
                    "openai:api-key".to_string()
                } else {
                    let label = self
                        .resolved_account_label(AccountProviderKind::OpenAi)
                        .or_else(crate::auth::codex::active_account_label)
                        .unwrap_or_else(|| "default".to_string());
                    format!("openai:oauth:{}", label)
                }
            }
            ActiveProvider::OpenRouter => {
                // The OpenRouter slot multiplexes the public aggregator, the
                // jcode subscription, and direct OpenAI-compatible profiles.
                let label = self
                    .active_openrouter_execution_provider()
                    .map(|execution| execution.runtime_display_name())
                    .unwrap_or_else(|| "OpenRouter".to_string());
                let runtime = jcode_env::var("JCODE_RUNTIME_PROVIDER").ok();
                crate::provider_activity::source_key_for_provider_label(&label, runtime.as_deref())
            }
            other => Self::provider_key(other).to_string(),
        }
    }
}
