// Purpose: Apply model, route, context cap and reasoning choices and reconcile provider changes.
// Invariants: Distinguish user selections from automatic routing and credit the model that served the turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/session_effort.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/provider_metadata_tests.rs
// ├── crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// └── crates/jcode-app-core/src/server/available_models_cache.rs
use super::*;

impl Agent {
    pub(in crate::agent) fn record_model_turn_usage(&mut self, turn_id: &str) {
        if crate::tool::remote_exec::reserved_worker_scope(&self.session.id) {
            return;
        }
        self.sync_bound_account_route();
        if self.session.is_debug {
            return;
        }
        let Some(mut route) = crate::model_usage::serving_route(
            self.provider.as_ref(),
            self.session.route_api_method.as_deref(),
        ) else {
            return;
        };
        match crate::model_usage::record_turn(turn_id, &route) {
            Ok(usage) => {
                route.usage = Some(usage);
                Bus::global().publish(BusEvent::ModelUsageUpdated(Box::new(route)));
            }
            Err(error) => logging::warn(&format!("Could not record model turn usage: {error}")),
        }
    }

    /// Set this session's compaction ceiling without changing daemon config.
    pub async fn set_context_cap(&mut self, max_context_tokens: Option<usize>) -> Result<usize> {
        let cap = max_context_tokens.filter(|cap| *cap > 0);
        let compaction = self.registry.compaction();
        let mut manager = compaction.write().await;
        let previous = self.session.context_cap;
        self.session.context_cap = cap;
        if let Err(error) = self.persist_session_now() {
            self.session.context_cap = previous;
            return Err(error);
        }
        manager.set_context_cap_override(cap);
        manager.set_budget_for_provider(self.provider.input_token_limit(), self.provider.name());
        Ok(manager.token_budget())
    }

    pub fn set_model(&mut self, model: &str) -> Result<()> {
        self.set_inherited_model(model, None)
    }

    pub(crate) fn set_inherited_model(
        &mut self,
        model: &str,
        automatic_source: Option<&str>,
    ) -> Result<()> {
        self.set_model_from_provider_state_event(
            model,
            crate::provider::ProviderModelSelectionSource::User,
            automatic_source,
        )
    }

    pub fn set_route_selection(
        &mut self,
        selection: &crate::provider::RouteSelection,
    ) -> Result<()> {
        self.set_route_selection_from_provider_state_event(
            selection,
            crate::provider::ProviderModelSelectionSource::User,
        )
    }

    /// Move to another Claude Code account because this one ran out of usage. The
    /// user chose nothing: the account the session leaves stays its assigned one.
    pub(crate) fn fail_over_to_route(
        &mut self,
        selection: &crate::provider::RouteSelection,
    ) -> Result<()> {
        let kind = crate::provider::AccountProviderKind::ClaudeCode;
        let home = self
            .provider
            .account_failover_home(kind)
            .or_else(|| self.provider.account_pin(kind))
            .or_else(|| {
                let label = self.provider.resolved_account_label(kind)?;
                match crate::session_accounts::pin_for_label(kind, &label) {
                    Ok(pin) => Some(pin),
                    Err(error) => {
                        logging::warn(&format!("Failover keeps no home account: {error:#}"));
                        None
                    }
                }
            });
        self.set_route_selection_from_provider_state_event(
            selection,
            crate::provider::ProviderModelSelectionSource::Startup,
        )?;
        self.provider.set_account_failover_home(kind, home.clone());
        if let Some(home) = home {
            let homes = &mut self.session.account_failover_home;
            homes.insert(kind.key().to_string(), home);
        }
        self.persist_session_best_effort("account failover home");
        Ok(())
    }

    pub(crate) fn set_route_selection_from_auth(
        &mut self,
        selection: &crate::provider::RouteSelection,
    ) -> Result<()> {
        self.set_route_selection_from_provider_state_event(
            selection,
            crate::provider::ProviderModelSelectionSource::Auth,
        )
    }

    fn set_route_selection_from_provider_state_event(
        &mut self,
        selection: &crate::provider::RouteSelection,
        source: crate::provider::ProviderModelSelectionSource,
    ) -> Result<()> {
        if matches!(source, crate::provider::ProviderModelSelectionSource::Auth) {
            self.provider.set_onboarding_route(selection)?;
        } else {
            self.provider.set_route_selection(selection)?;
        }
        self.adopt_provider_account_pins();
        let resolved_model = self.provider.model();
        self.session.provider_key = Some(selection.runtime_key.stable_id());
        self.session.pin_route(selection.api_method.clone());
        self.session.gateway_binding = self.provider.gateway_binding();
        self.session.allow_model_fallback = self.provider.automatic_model_fallback();
        self.session.model = Some(self.provider_model());
        let event = crate::provider::ProviderStateEvent::selected_model(source, resolved_model);
        self.provider_runtime_state.apply(event);
        self.refresh_compaction_budget();
        if source == crate::provider::ProviderModelSelectionSource::User {
            self.turn_ownership.observer().record_user_choice();
            self.persist_user_choice_best_effort("route selection");
        } else {
            self.persist_session_best_effort("route selection");
        }
        self.log_env_snapshot("set_route_selection");
        Ok(())
    }

    pub(crate) fn set_model_from_auth(&mut self, model: &str) -> Result<()> {
        self.set_model_from_provider_state_event(
            model,
            crate::provider::ProviderModelSelectionSource::Auth,
            None,
        )
    }

    fn set_model_from_provider_state_event(
        &mut self,
        model: &str,
        source: crate::provider::ProviderModelSelectionSource,
        automatic_source: Option<&str>,
    ) -> Result<()> {
        crate::provider::set_model_with_auth_refresh(self.provider.as_ref(), model)?;
        self.adopt_provider_account_pins();
        if self.unresolved_relay_route() {
            // A successful manual choice replaces the unavailable relay pin,
            // even when the local provider does not expose an active method.
            self.session.route_api_method = None;
        }
        let resolved_model = self.provider.model();
        if let Some(method) = automatic_source {
            self.provider
                .set_account_failover_for(&resolved_model, method, true);
        }
        if self.provider.name() == "serverless" {
            self.session
                .record_model_switch(self.provider.as_ref(), model);
        } else {
            // Session::record_model_switch minus its relay branch, except that a
            // retained saved-account label is not evidence that requests use OAuth.
            self.session
                .record_model_provider(self.provider.as_ref(), model);
            self.session.allow_account_failover = false;
            self.session.allow_model_fallback = false;
            if self.on_claude_code() {
                self.sync_cli_route();
            } else if self.provider.name().eq_ignore_ascii_case("antigravity") {
                self.session.route_api_method = Some("acp".into());
            } else if let Some(method) = self.provider.active_route_api_method() {
                self.session.route_api_method = Some(method);
            } else if let Some((method, label)) = self.observed_oauth_account_route() {
                self.session.route_api_method = Some(format!("{method}@{label}"));
            } else if self
                .session
                .route_api_method
                .as_deref()
                .is_some_and(|method| {
                    jcode_provider_core::oauth_account_label(method).is_some()
                        || (self.provider.active_resolved_credential()
                            == Some(jcode_provider_core::ResolvedCredential::ApiKey)
                            && matches!(method, "claude-oauth" | "openai-oauth"))
                })
            {
                self.session.route_api_method = None;
            }
        }
        self.session.model = Some(self.provider_model());
        let event = crate::provider::ProviderStateEvent::selected_model(source, resolved_model);
        self.provider_runtime_state.apply(event);
        self.refresh_compaction_budget();
        if source == crate::provider::ProviderModelSelectionSource::User {
            self.turn_ownership.observer().record_user_choice();
            self.persist_user_choice_best_effort("model selection");
        } else {
            self.persist_session_best_effort("model selection");
        }
        self.log_env_snapshot("set_model");
        Ok(())
    }

    pub(crate) fn provider_model_selection_generation(&self) -> u64 {
        self.provider_runtime_state.selection_generation()
    }

    pub(crate) fn user_selected_provider_model_after(&self, generation: u64) -> bool {
        self.provider_runtime_state.user_selected_after(generation)
    }

    pub fn restore_reasoning_effort_from_session(&mut self) {
        if let Some(effort) = self.session.reasoning_effort.clone() {
            self.reasoning_effort_user_override = true;
            if let Err(e) = self.provider.set_reasoning_effort(&effort) {
                crate::logging::error(&format!(
                    "Failed to restore session reasoning effort '{}': {}",
                    effort, e
                ));
            }
        } else {
            self.reasoning_effort_user_override = false;
            self.session.reasoning_effort = self.provider.reasoning_effort();
        }
        self.jarvis_default_effort_applied = false;
        // Mirror the effort into the deadlock-free side-table so server handlers
        // (e.g. the swarm seed handler) can learn this session's effort without
        // taking the agent lock.
        crate::session_effort::record_session_effort(
            &self.session.id,
            self.session.reasoning_effort.as_deref(),
        );
    }

    /// Run on `source`'s model, route, reasoning effort and account pins, the
    /// way resuming `source` would. `/clear` builds its new session from the
    /// connection's provider, which never saw the choices made on `source`.
    pub(crate) fn inherit_model_choice_from(&mut self, source: &Agent) -> anyhow::Result<()> {
        let from = &source.session;
        self.session.model = from.model.clone();
        self.session.inherit_provider_route(from);
        self.session.reasoning_effort = from.reasoning_effort.clone();
        self.session.account_pins = from.account_pins.clone();
        self.session.account_failover = from.account_failover;
        self.session.account_failover_home = from.account_failover_home.clone();
        if from.needs_gateway_check() {
            self.provider = source.provider_fork();
            from.restore_gateway(self.provider.as_ref())?;
            self.provider.set_session_id(&self.session.id);
        } else {
            self.restore_session_model_from_session();
        }
        self.restore_reasoning_effort_from_session();
        self.restore_account_pins_from_session();
        Ok(())
    }

    /// Default Jarvis root sessions to `none` reasoning effort for low-latency
    /// voice interaction, while preserving any explicit user or session override.
    pub(crate) fn apply_jarvis_default_reasoning_effort(&mut self) -> Option<Option<String>> {
        if self.reasoning_effort_user_override || self.jarvis_default_effort_applied {
            return None;
        }
        let config = crate::tool::sdk::config(self.session_id())?;
        if !self.is_jarvis_root(&config) {
            return None;
        }
        self.jarvis_default_effort_applied = true;
        if self.provider.reasoning_effort().as_deref() == Some("none") {
            return None;
        }
        match self.provider.set_reasoning_effort("none") {
            Ok(()) => {
                let current = self.provider.reasoning_effort();
                self.session.reasoning_effort = current.clone();
                crate::session_effort::record_session_effort(&self.session.id, current.as_deref());
                self.log_env_snapshot("jarvis_default_reasoning_effort");
                Some(current)
            }
            Err(e) => {
                crate::logging::debug(&format!(
                    "Skipping Jarvis default reasoning effort 'none' for {}: {}",
                    self.provider.model(),
                    e
                ));
                None
            }
        }
    }

    pub fn set_reasoning_effort(&mut self, effort: &str) -> Result<Option<String>> {
        let prev_model = self.provider.model();
        self.provider.set_reasoning_effort(effort)?;
        self.reasoning_effort_user_override = true;
        let current = self.provider.reasoning_effort();
        // Some routes change their context window with the level (ChatGPT
        // web: Instant 52K, Thinking 262K, Pro 410K).
        self.refresh_compaction_budget();
        self.session.reasoning_effort = current.clone();
        let new_model = self.provider.model();
        if new_model != prev_model {
            self.session.model = Some(self.provider_model());
            let event = crate::provider::ProviderStateEvent::selected_model(
                crate::provider::ProviderModelSelectionSource::User,
                new_model,
            );
            self.provider_runtime_state.apply(event);
            self.refresh_compaction_budget();
        }
        // Keep the side-table in sync (see `restore_reasoning_effort_from_session`).
        crate::session_effort::record_session_effort(&self.session.id, current.as_deref());
        self.log_env_snapshot("set_reasoning_effort");
        self.session.save_prepared()?;
        Ok(current)
    }
}

impl Agent {
    pub(in crate::agent) fn sync_route_change_after_stream(
        &mut self,
        event_tx: &mpsc::UnboundedSender<ServerEvent>,
        model_at_request_start: &str,
        provider_at_request_start: &str,
        credential_at_request_start: &Option<jcode_provider_core::ResolvedCredential>,
        oauth_email_at_request_start: &Option<crate::protocol::ProviderOAuthEmail>,
        oauth_account_label_at_request_start: &Option<String>,
    ) {
        // Same-provider account failover can move this session's pin during
        // the request. Persist and announce it on every exit path too.
        self.sync_account_pins_after_stream(Some(event_tx));
        let model_after_stream = self.provider.model();
        let provider_after_stream = self.provider.display_name();
        let route_changed = model_after_stream != model_at_request_start
            || provider_after_stream != provider_at_request_start;
        if route_changed {
            logging::warn(&format!(
                "Provider switched route mid-request: '{}' ({}) -> '{}' ({}) (resyncing session/UI)",
                model_at_request_start,
                provider_at_request_start,
                model_after_stream,
                provider_after_stream
            ));
            self.session.model = Some(self.provider_model());
            self.provider_runtime_state.apply(
                crate::provider::ProviderStateEvent::RuntimeModelObserved {
                    model: model_after_stream.clone(),
                },
            );
            self.persist_session_best_effort("model fallback");
        }
        // Refresh authoritative credential identity after every upstream
        // request, including auto credential resolution and OAuth failover.
        let oauth_email_after_stream = crate::server::provider_oauth_email(self.provider.as_ref());
        let credential_after_stream = self.provider.active_resolved_credential();
        let oauth_account_label_after_stream = self.provider.serving_oauth_account_label();
        if (route_changed
            || credential_after_stream != *credential_at_request_start
            || oauth_email_after_stream != *oauth_email_at_request_start
            || oauth_account_label_after_stream != *oauth_account_label_at_request_start)
            && let Err(error) = event_tx.send(ServerEvent::ModelChanged {
                route_selection: None,
                id: 0,
                // With the pinned upstream, or clients take it for an unpin.
                model: self.provider_model(),
                provider_name: Some(provider_after_stream),
                context_window: Some(self.provider.context_window() as u64),
                error: None,
                resolved_credential: credential_after_stream,
                provider_oauth_email: oauth_email_after_stream,
                provider_oauth_account_label: oauth_account_label_after_stream,
                reasoning_effort: self.provider.reasoning_effort(),
            })
        {
            logging::debug(&format!("Could not publish provider route change: {error}"));
        }
    }
}
