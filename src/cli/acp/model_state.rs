//! Purpose: Project daemon model catalog snapshots into ACP session state.
//! Invariants: Missing catalog fields and the daemon's own same-model updates preserve the selected route. A model or provider change, a named route, or a reply to an untracked request replaces it.
//! Outbound module/file tree:
//! src/cli/acp/model_state.rs
//! ├── src/cli/acp.rs
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/model_state.rs
//! └── src/cli/acp.rs
use super::*;
pub(super) fn apply_model_catalog(
    state: &mut SessionUiState,
    provider: Option<String>,
    model: Option<String>,
    models: Vec<String>,
    routes: Vec<crate::provider::ModelRoute>,
    effort: Option<String>,
) {
    let provider_changed = state.name_model(provider, model);
    state.available_models = models;
    // The daemon strips routes from catalogs too large to broadcast. Like the TUI,
    // keep the routes this session knows until the provider changes.
    if !routes.is_empty() || provider_changed {
        state.available_model_routes = routes;
    }
    if effort.is_some() {
        state.reasoning_effort = effort;
    }
}
impl SessionUiState {
    /// Whether `model` names the model this session is on. OpenRouter's own reports
    /// leave out the upstream a route pins: `vendor/m` for `vendor/m@Upstream`.
    fn is_on_model(&self, model: &str) -> bool {
        let known = self.model.as_deref();
        known == Some(model)
            || known
                .and_then(|known| known.split_once('@'))
                .is_some_and(|(unpinned, _)| unpinned == model)
    }
    /// The daemon says what the session is on; `None` says nothing. A model or
    /// provider it was not on ends the selected route. True for another provider.
    pub(super) fn name_model(&mut self, provider: Option<String>, model: Option<String>) -> bool {
        let provider_changed = provider
            .as_ref()
            .is_some_and(|provider| self.provider_name.as_ref() != Some(provider));
        let model = model.filter(|model| provider_changed || !self.is_on_model(model));
        if provider_changed || model.is_some() {
            self.forget_route();
        }
        self.provider_name = provider.or(self.provider_name.take());
        self.model = model.or(self.model.take());
        provider_changed
    }
    /// The daemon left the model or provider the route was selected with. The route
    /// that a refusal of a queued change would restore belongs to that model too.
    pub(super) fn forget_route(&mut self) {
        self.selected_route = None;
        if let Some(queued) = &mut self.deferred_route {
            queued.previous = None;
        }
    }
    /// Record the route the session is on, and its account when it is a Claude Code one.
    pub(super) fn select_route(&mut self, selection: Option<crate::provider::RouteSelection>) {
        use crate::provider::ModelRouteApiMethod;
        if let Some(selection) = &selection
            && matches!(
                ModelRouteApiMethod::parse(&selection.api_method),
                ModelRouteApiMethod::ClaudeCode { .. }
            )
        {
            self.claude_code_method = Some(selection.api_method.clone());
        }
        self.selected_route = selection;
    }
    /// Take the session's Claude Code account from a daemon snapshot. A selected
    /// route already names its account, and a failover must not replace that. An
    /// unpinned session follows the default login, whatever that is called.
    pub(super) fn adopt_accounts(&mut self, accounts: &[crate::protocol::SessionAccountInfo]) {
        let account = accounts
            .iter()
            .find(|account| account.provider == "claude-code")
            // A failover's backup is not the choice; the account it stands in for is.
            .map(|account| account.home.as_deref().unwrap_or(account));
        if let (None, Some(account)) = (&self.selected_route, account) {
            let pinned = account.label.as_deref().filter(|_| account.pinned);
            self.claude_code_method = pinned.map(|label| {
                crate::provider::claude_code_api_method((!account.is_default).then_some(label))
            });
        }
    }
    /// Keep the route `old` held on a daemon that went away: the account the next
    /// daemon restored may be a failover's, not a choice. Returns the change still
    /// queued on the old daemon, which the next one was never asked for.
    pub(super) fn inherit_route(&mut self, old: &Self) -> Option<String> {
        let queued = old.deferred_route.as_ref();
        if self.model == old.model && self.provider_name == old.provider_name {
            self.claude_code_method = old.claude_code_method.clone();
            self.selected_route = queued
                .map_or(&old.selected_route, |queued| &queued.previous)
                .clone();
        }
        queued.map(|queued| queued.value.clone())
    }
    pub(super) fn apply_model_event(&mut self, event: &ServerEvent) -> bool {
        match event {
            ServerEvent::AvailableModelsUpdated {
                provider_name,
                provider_model,
                available_models,
                available_model_routes,
            } => {
                apply_model_catalog(
                    self,
                    provider_name.clone(),
                    provider_model.clone(),
                    available_models.clone(),
                    available_model_routes.clone(),
                    None,
                );
                true
            }
            ServerEvent::ModelChanged {
                id,
                model,
                provider_name,
                error,
                reasoning_effort,
                route_selection,
                ..
            } => {
                if *id != 0 && *id <= self.last_model_reply {
                    return false;
                }
                let deferred = self.deferred_route.take_if(|deferred| deferred.id == *id);
                if error.is_some() {
                    // The daemon refused a change this client already showed as made.
                    let Some(deferred) = deferred else {
                        return false;
                    };
                    self.selected_route = deferred.previous;
                    return true;
                }
                if *id != 0 {
                    self.last_model_reply = *id;
                    // The daemon answers in order, so an older queued change is settled.
                    self.deferred_route.take_if(|deferred| deferred.id < *id);
                }
                if *id == 0 {
                    self.name_model(provider_name.clone(), Some(model.clone()));
                }
                if let Some(route) = route_selection {
                    self.select_route(Some(route.clone()));
                } else if let Some(deferred) = deferred {
                    self.select_route(deferred.requested);
                } else if *id != 0 {
                    // Id 0 with the same model and provider reaches this client from
                    // a turn only: a serving refresh or an automatic account failover.
                    // Neither is a choice, so the assigned route stays. A reply to a
                    // request this client does not track is one it cannot explain.
                    self.selected_route = None;
                }
                let model = match &self.model {
                    // Keep the pinned spelling, which finds the route again.
                    Some(known) if *id == 0 => known.clone(),
                    _ => model.clone(),
                };
                self.apply_model_changed(model, provider_name.clone(), reasoning_effort.clone());
                true
            }
            // An effort can live in the model's name, so its change can name a model.
            ServerEvent::ReasoningEffortChanged {
                id,
                effort,
                model,
                error,
            } => {
                let queued = self.deferred_effort.take_if(|(queued, _)| queued == id);
                if error.is_some() {
                    let Some((_, previous)) = queued else {
                        return false;
                    };
                    self.reasoning_effort = previous;
                    return true;
                }
                self.name_model(None, model.clone());
                self.reasoning_effort = effort.clone();
                true
            }
            _ => false,
        }
    }
    pub(super) fn from_history_fields(
        provider_name: Option<String>,
        provider_model: Option<String>,
        available_models: Vec<String>,
        available_model_routes: Vec<crate::provider::ModelRoute>,
        reasoning_effort: Option<String>,
    ) -> Self {
        Self {
            provider_name,
            model: provider_model,
            available_models,
            available_model_routes,
            reasoning_effort,
            ..Default::default()
        }
    }
    pub(super) fn context_limit(&self) -> u64 {
        self.model
            .as_deref()
            .and_then(|model| {
                crate::provider::context_limit_for_model_with_provider(
                    model,
                    self.provider_name.as_deref(),
                )
            })
            .unwrap_or(crate::provider::DEFAULT_CONTEXT_LIMIT) as u64
    }
}
