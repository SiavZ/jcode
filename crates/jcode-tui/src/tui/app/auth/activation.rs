// Purpose: Refresh provider routes after login and adopt eligible onboarding or Azure models.
// Invariants: Respect a later manual model selection and preserve the current route for Copilot refreshes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_events.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn onboarding_should_prefer_strongest_model(&self) -> bool {
        if !self.onboarding_flow_active() {
            return false;
        }

        let provider_config = &crate::config::config().provider;
        let has_explicit_default = provider_config
            .default_provider
            .as_deref()
            .is_some_and(|provider| !provider.trim().is_empty())
            || provider_config
                .default_model
                .as_deref()
                .is_some_and(|model| !model.trim().is_empty());
        let runtime_provider_explicit = jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT")
            .ok()
            .is_some_and(|value| {
                let value = value.trim().to_ascii_lowercase();
                matches!(value.as_str(), "1" | "true" | "yes" | "on")
            });

        !has_explicit_default && !runtime_provider_explicit
    }

    pub(super) fn trigger_provider_auth_changed(
        &mut self,
        provider_hint: Option<&str>,
        prefer_strongest: bool,
        select_local_model: bool,
    ) {
        crate::logging::auth_event(
            "auth_changed_triggered",
            self.provider.name(),
            &[("surface", "tui")],
        );
        crate::bus::Bus::global().publish(crate::bus::BusEvent::UiActivity(
            crate::bus::UiActivity::auth(
                Some(self.session.id.clone()),
                "",
                Some("Auth: refreshing model routes..."),
            ),
        ));
        // Remote mode forwards the auth change to the server immediately after
        // this handler returns. Refreshing the client-side provider as well used
        // to duplicate every catalog network request and could race the first
        // onboarding prompt with a second model switch.
        if self.is_remote {
            return;
        }
        let provider = Arc::clone(&self.provider);
        let auth = provider_hint
            .filter(|hint| *hint == "copilot")
            .and_then(auth_events::auth_changed_event_for_login_provider);
        let preserve_model = auth.as_ref().is_some_and(|auth| auth.preserve_model);
        let activation_request = crate::auth::lifecycle::AuthActivationRequest::new(
            provider_hint.map(str::to_string),
            auth,
        );
        let session_id = self.session.id.clone();
        let auto_selection_active = Arc::clone(&self.onboarding_auto_model_selection_active);
        let auto_selection_baseline = Arc::clone(&self.onboarding_auto_model_selection_baseline);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let activation =
                    crate::auth::lifecycle::activate_auth_change(&activation_request);
                if preserve_model {
                    provider.on_auth_changed_preserve_current_provider();
                } else {
                    provider.on_auth_changed();
                }
                if select_local_model && activation.provider_id.is_some() {
                    let model_before_catalog_wait = provider.model();
                    // Select from hot/local routes once. Live catalogs publish
                    // ModelsUpdated and are handled by the UI without holding the
                    // login flow in a polling loop.
                    'select_local: {
                        let routes = provider.model_routes();
                        let selection = if prefer_strongest {
                            if !auto_selection_active.load(std::sync::atomic::Ordering::Acquire)
                                || provider.model() != model_before_catalog_wait
                            {
                                break 'select_local;
                            }
                            let Some(route) =
                                crate::auth::lifecycle::globally_preferred_default_route(&routes)
                            else {
                                break 'select_local;
                            };
                            let exact_route = crate::provider::RouteSelection::from_model_route(&route);
                            let default_selection =
                                crate::provider::MultiProvider::default_model_selection_from_route(
                                    &route.model,
                                    &route.api_method,
                                    &route.provider,
                                );
                            Some((
                                route.model,
                                exact_route.routed_model_spec(),
                                default_selection.provider_key,
                                Some(exact_route),
                            ))
                        } else {
                            let current_model = provider.model();
                            crate::auth::lifecycle::provider_model_to_select_after_auth_with_configured_default(
                                &activation,
                                crate::config::config().provider.default_model.as_deref(),
                                Some(&current_model),
                                &routes,
                            )
                            .map(|model| {
                                let model_request =
                                    activation.model_switch_request(provider.name(), &model);
                                let provider_key = crate::provider::MultiProvider::session_provider_key_for_model_request(
                                    &model_request,
                                    provider.name(),
                                );
                                (model, model_request, provider_key, None)
                            })
                        };
                        let Some((model, model_request, provider_key, exact_route)) = selection else {
                            break 'select_local;
                        };
                        if prefer_strongest
                            && (!auto_selection_active
                                .load(std::sync::atomic::Ordering::Acquire)
                                || provider.model() != model_before_catalog_wait)
                        {
                            break 'select_local;
                        }
                        let applied = exact_route.as_ref().map_or_else(
                            || provider.set_model(&model_request),
                            |selection| provider.set_onboarding_route(selection),
                        );
                        if applied.is_ok() {
                            *auto_selection_baseline
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                Some(provider.model());
                            crate::bus::Bus::global().publish_models_updated();
                            crate::bus::Bus::global().publish(
                                crate::bus::BusEvent::ProviderModelActivated {
                                    session_id: session_id.clone(),
                                    model: model.clone(),
                                    provider_key,
                                    message: format!(
                                        "Login ready. Switched to the strongest available default model: {model}."
                                    ),
                                    open_picker: false,
                                },
                            );
                        }
                    }
                }
                // Hot provider initialization is complete even if live catalog
                // prefetches are still running. Wake the picker now so it can use
                // the newly available routes instead of the pre-login snapshot.
                crate::bus::Bus::global().publish(crate::bus::BusEvent::AuthCatalogRefreshReady);
            });
        } else {
            let activation = crate::auth::lifecycle::activate_auth_change(&activation_request);
            if preserve_model {
                provider.on_auth_changed_preserve_current_provider();
            } else {
                provider.on_auth_changed();
            }
            if select_local_model && activation.provider_id.is_some() {
                let routes = provider.model_routes();
                if prefer_strongest {
                    if let Some(route) =
                        crate::auth::lifecycle::globally_preferred_default_route(&routes)
                    {
                        let selection = crate::provider::RouteSelection::from_model_route(&route);
                        let model_request = selection.routed_model_spec();
                        if provider.set_onboarding_route(&selection).is_ok() {
                            self.finalize_model_switch(&model_request);
                        }
                    }
                } else {
                    let current_model = provider.model();
                    if let Some(model) = crate::auth::lifecycle::provider_model_to_select_after_auth_with_configured_default(
                        &activation,
                        crate::config::config().provider.default_model.as_deref(),
                        Some(&current_model),
                        &routes,
                    ) {
                        let model_request =
                            activation.model_switch_request(provider.name(), &model);
                        if provider.set_model(&model_request).is_ok() {
                            self.finalize_model_switch(&model_request);
                        }
                    }
                }
            }
            self.finish_auth_catalog_refresh();
        }
    }

    /// Adopt a better route delivered by a background catalog refresh, but
    /// never override a model the user selected after onboarding began.
    pub(in crate::tui::app) fn maybe_apply_event_driven_onboarding_model(&mut self) {
        if !self
            .onboarding_auto_model_selection_active
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let baseline = self
            .onboarding_auto_model_selection_baseline
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if baseline.as_deref() != Some(self.provider.model().as_str()) {
            self.onboarding_auto_model_selection_active
                .store(false, std::sync::atomic::Ordering::Release);
            return;
        }
        let routes = self.provider.model_routes();
        let Some(route) = crate::auth::lifecycle::globally_preferred_default_route(&routes) else {
            return;
        };
        let selection = crate::provider::RouteSelection::from_model_route(&route);
        let model_request = selection.routed_model_spec();
        if self.provider.set_onboarding_route(&selection).is_err() {
            return;
        }
        let model = self.finalize_model_switch(&model_request);
        *self
            .onboarding_auto_model_selection_baseline
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(model);
    }

    pub(super) fn login_provider_is_azure(provider: &str) -> bool {
        let provider = provider.trim();
        provider.eq_ignore_ascii_case("azure")
            || provider.eq_ignore_ascii_case("azure-openai")
            || provider.eq_ignore_ascii_case("azure openai")
    }

    pub(super) fn activate_azure_runtime_model_after_login(&mut self) {
        let activated_model = match crate::provider::activation::apply_azure_openai_runtime() {
            Ok(model) => model,
            Err(error) => {
                let message = error.to_string();
                crate::logging::auth_event(
                    "auth_changed_runtime_activation_failed",
                    "azure-openai",
                    &[("surface", "tui"), ("reason", message.as_str())],
                );
                self.trigger_provider_auth_changed(Some("azure-openai"), false, true);
                return;
            }
        };

        // Rebuild the OpenAI-compatible transport under the Azure runtime before
        // selecting the configured deployment. This is local-only state; it does
        // not send a prompt or resume an upstream conversation.
        self.provider.on_auth_changed();

        let Some(model) = activated_model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
        else {
            crate::bus::Bus::global().publish_models_updated();
            return;
        };

        let model_request = if self.provider.name().eq_ignore_ascii_case("openrouter") {
            model.to_string()
        } else {
            format!("openrouter:{}", model)
        };

        match self.provider.set_model(&model_request) {
            Ok(()) => {
                let active_model = self.finalize_model_switch(&model_request);
                crate::bus::Bus::global().publish_models_updated();
                crate::logging::auth_event(
                    "auth_changed_runtime_model_applied",
                    "azure-openai",
                    &[("surface", "tui"), ("provider_session", "reset")],
                );
                self.set_status_notice(format!("Login: Azure OpenAI ready ({})", active_model));
            }
            Err(error) => {
                let message = error.to_string();
                crate::logging::auth_event(
                    "auth_changed_runtime_model_failed",
                    "azure-openai",
                    &[("surface", "tui"), ("reason", message.as_str())],
                );
                crate::bus::Bus::global().publish_models_updated();
            }
        }
    }
}
