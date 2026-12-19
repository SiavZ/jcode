// Purpose: Defer a single validation request until the displayed model and catalog are ready or the wait expires.
// Invariants: Use the selected session model for remote validation and condense failures before presenting them.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/model_names/families.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
use super::super::onboarding_flow::OnboardingPendingValidation;
use super::App;

impl App {
    /// Friendly label for the active default model, including the reasoning
    /// effort tier when one applies (e.g. "GPT-5.5 (low)"). Used by the
    /// onboarding new-session validation line.
    fn onboarding_default_model_label(&self) -> String {
        let model = self.onboarding_default_model_id();
        let pretty = super::super::model_names::pretty_model_display_name(&model);
        match self.provider.reasoning_effort() {
            Some(effort) if !effort.trim().is_empty() && effort != "none" => {
                let effort_label = super::super::helpers::effort_display_label(&effort);
                format!("{} ({})", pretty, effort_label.to_ascii_lowercase())
            }
            _ => pretty,
        }
    }

    /// Resolve the raw id of the default model the new-session screen is about
    /// to use. In remote/client mode the live model is reported by the server,
    /// so prefer the same resolution the header uses; fall back to the session
    /// model and finally the local provider's model.
    fn onboarding_default_model_id(&self) -> String {
        if self.is_remote
            && let Some(model) = self.effective_remote_provider_model()
        {
            return model;
        }
        self.session
            .model
            .clone()
            .filter(|m| !m.trim().is_empty() && !m.eq_ignore_ascii_case("unknown"))
            .unwrap_or_else(|| self.provider.model())
    }

    /// Request a one-shot, lightweight live validation of the auto-selected
    /// default model for the clean new-session screen. We want a single line
    /// that tells the user their default model is actually working, rather than
    /// the usual login/import status spam.
    ///
    /// In remote/client mode the live default model is reported by the server
    /// asynchronously, so firing immediately can race ahead of the model id
    /// being known (resolving to "unknown" and validating the wrong provider).
    /// Instead we record a pending request and let `onboarding_tick` fire it
    /// once a concrete model id is available (or a short timeout elapses).
    pub(in crate::tui::app) fn onboarding_validate_default_model(&mut self) {
        if !crate::auth::AuthStatus::check_fast().has_any_available() {
            return;
        }
        // After a login/import, provider activation and strongest-model selection
        // finish asynchronously in both local and remote mode. The pre-login
        // default is often already a concrete id, so validating immediately would
        // ping the stale provider and make Continue look broken. Defer until the
        // auth catalog refresh completes (or a short timeout).
        if self.recent_authenticated_provider.is_some() && self.auth_catalog_refresh_pending {
            self.onboarding_pending_model_validation =
                Some(OnboardingPendingValidation::awaiting_catalog_refresh(
                    self.session.id.clone(),
                    self.remote_model_catalog_generation,
                ));
            return;
        }
        // If we already know a concrete model (typically local mode), run it
        // right away; otherwise defer to the tick loop until the server reports
        // the live model id.
        if self.onboarding_default_model_id_is_concrete() {
            self.onboarding_spawn_model_validation();
        } else {
            self.onboarding_pending_model_validation =
                Some(OnboardingPendingValidation::new(self.session.id.clone()));
        }
    }

    /// Whether we currently have a concrete (non-"unknown") default model id to
    /// validate. In remote mode this becomes true once the server reports the
    /// live model.
    fn onboarding_default_model_id_is_concrete(&self) -> bool {
        let model = self.onboarding_default_model_id();
        let trimmed = model.trim();
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("unknown")
    }

    /// Spawn the background validation ping for the current default model.
    fn onboarding_spawn_model_validation(&mut self) {
        let Some(provider) = self.onboarding_validation_provider() else {
            return;
        };
        let model_label = self.onboarding_default_model_label();
        let provider_key = crate::session::derive_session_provider_key(provider.name());
        let session_id = self.session.id.clone();
        // Whether to also run a definitive live Copilot auth check. Copilot is
        // unusual: a local GitHub token can exist while the account is banned or
        // not entitled, so the presence-only probe used by the readiness summary
        // would otherwise show a banned account as "Ready to use". We skip it
        // when Copilot is the default provider (the model ping already covers
        // it) or when no Copilot credentials are present locally.
        let verify_copilot = provider_key.as_deref() != Some("copilot")
            && crate::auth::copilot::has_copilot_credentials_fast();
        self.set_status_notice(format!("Checking {model_label}..."));
        tokio::spawn(async move {
            // Run the definitive Copilot auth check first so its validation
            // record is persisted (and the auth cache invalidated) before the
            // readiness summary reads `check_fast()` below.
            if verify_copilot {
                let _ = crate::auth::copilot::verify_copilot_credentials_live_default().await;
            }
            let (ok, detail) = match Self::onboarding_run_model_validation(provider).await {
                Ok(()) => (true, None),
                Err(err) => (false, Some(Self::onboarding_trim_validation_error(&err))),
            };
            crate::bus::Bus::global().publish(crate::bus::BusEvent::OnboardingModelValidated(
                crate::bus::OnboardingModelValidated {
                    session_id,
                    model_label,
                    provider_key,
                    ok,
                    detail,
                },
            ));
        });
    }

    /// Drive a pending (deferred) model validation from the onboarding tick.
    /// Returns true if it fired this tick. Fires once a concrete model id is
    /// known, or after a short resolve timeout so the line always appears.
    pub(in crate::tui::app) fn onboarding_tick_model_validation(&mut self) -> bool {
        let Some(pending) = self.onboarding_pending_model_validation.as_ref() else {
            return false;
        };
        if pending.session_id != self.session.id {
            // Session changed out from under us; drop the stale request.
            self.onboarding_pending_model_validation = None;
            return false;
        }
        if !self.onboarding_pending_validation_ready_to_fire() {
            return false;
        }
        self.onboarding_pending_model_validation = None;
        self.onboarding_spawn_model_validation();
        true
    }

    /// Whether the currently-pending validation should fire this tick. Pure
    /// decision logic (no side effects) so it can be unit-tested without the
    /// `tokio::spawn` in `onboarding_spawn_model_validation`.
    ///
    /// When waiting for the post-login catalog refresh, hold until the remote
    /// catalog generation advances or the local auth-refresh flag clears, so we
    /// validate the freshly-selected model rather than the stale pre-login
    /// default. The resolve timeout is always a backstop.
    pub(in crate::tui::app) fn onboarding_pending_validation_ready_to_fire(&self) -> bool {
        let Some(pending) = self.onboarding_pending_model_validation.as_ref() else {
            return false;
        };
        let timed_out = pending.resolve_timed_out();
        if pending.await_catalog_refresh {
            let refreshed = if self.is_remote {
                self.remote_model_catalog_generation > pending.catalog_generation_at_request
            } else {
                !self.auth_catalog_refresh_pending
            };
            return refreshed || timed_out;
        }
        self.onboarding_default_model_id_is_concrete() || timed_out
    }

    /// Build the provider used for the onboarding model-validation ping.
    ///
    /// In local mode we fork the live provider. In remote/client mode the app's
    /// `self.provider` is a `NullProvider` (real turns run in the backend), so
    /// we spin up a real local provider and pin it to the displayed session
    /// model so the ping exercises the same model the user is about to use.
    fn onboarding_validation_provider(
        &self,
    ) -> Option<std::sync::Arc<dyn crate::provider::Provider>> {
        if !self.is_remote {
            return Some(self.provider.fork());
        }
        let provider: std::sync::Arc<dyn crate::provider::Provider> =
            std::sync::Arc::new(crate::provider::MultiProvider::new_fast());
        let model = self.onboarding_default_model_id();
        if !model.trim().is_empty() && !model.eq_ignore_ascii_case("unknown") {
            // Best-effort: if the model can't be set locally we still ping the
            // provider default, which is enough to confirm credentials work.
            let _ = provider.set_model(&model);
        }
        Some(provider)
    }

    /// Run the lightweight live validation ping against the active provider.
    /// Succeeds as long as the provider returns any non-empty completion.
    async fn onboarding_run_model_validation(
        provider: std::sync::Arc<dyn crate::provider::Provider>,
    ) -> anyhow::Result<()> {
        let (reply, usage) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            provider.complete_simple_with_usage(
                "Reply with exactly: OK",
                "You are validating connectivity. Reply with exactly: OK",
            ),
        )
        .await
        .map_err(|_| anyhow::anyhow!("timed out after 30s"))?
        .inspect_err(|error| {
            crate::telemetry::record_simple_completion_failure_usage(
                None,
                crate::telemetry::UsageSource::Sidecar,
                error,
            );
        })?;
        crate::telemetry::record_simple_completion_usage(
            None,
            provider.name(),
            &provider.model(),
            crate::telemetry::UsageSource::Sidecar,
            usage,
        );
        if reply.trim().is_empty() {
            anyhow::bail!("empty response");
        }
        Ok(())
    }

    /// Condense a validation error into a short, user-facing detail string.
    ///
    /// Provider errors are often a full JSON blob on a single line; we map the
    /// common cases to a tidy phrase so the onboarding summary stays readable,
    /// and otherwise fall back to a clipped first line.
    fn onboarding_trim_validation_error(err: &anyhow::Error) -> String {
        let msg = err.to_string();
        let lower = msg.to_ascii_lowercase();
        // Common, recognizable failures get a short canonical phrase.
        if lower.contains("401")
            || lower.contains("unauthorized")
            || lower.contains("invalid authentication")
            || lower.contains("invalid api key")
            || lower.contains("invalid x-api-key")
        {
            return "login expired or invalid".to_string();
        }
        if lower.contains("timed out") || lower.contains("timeout") {
            return "timed out".to_string();
        }
        if lower.contains("429") || lower.contains("rate limit") {
            return "rate limited".to_string();
        }
        if lower.contains("empty response") {
            return "no response".to_string();
        }
        let first_line = msg.lines().next().unwrap_or(&msg).trim();
        let trimmed: String = first_line.chars().take(100).collect();
        if trimmed.is_empty() {
            "unknown error".to_string()
        } else {
            trimmed
        }
    }
}
