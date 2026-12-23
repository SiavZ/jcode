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
    let provider_changed = provider
        .as_ref()
        .is_some_and(|p| state.provider_name.as_ref() != Some(p));
    if model
        .as_ref()
        .is_some_and(|m| state.model.as_ref() != Some(m))
        || provider_changed
    {
        state.selected_route = None;
    }
    if provider.is_some() {
        state.provider_name = provider;
    }
    if model.is_some() {
        state.model = model;
    }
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
    /// route already names its account, and a failover must not replace that.
    pub(super) fn adopt_accounts(&mut self, accounts: &[crate::protocol::SessionAccountInfo]) {
        let account = accounts
            .iter()
            .find(|account| account.provider == "claude-code")
            .and_then(|account| Some((account.label.as_deref()?, account.is_default)));
        if let (None, Some((label, is_default))) = (&self.selected_route, account) {
            self.claude_code_method = Some(crate::provider::claude_code_api_method(
                (!is_default).then_some(label),
            ));
        }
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
                let deferred = self.deferred_route.take_if(|deferred| deferred.id == *id);
                if error.is_some() {
                    // The daemon refused a change this client already showed as made.
                    let Some(deferred) = deferred else {
                        return false;
                    };
                    self.selected_route = deferred.previous;
                    return true;
                }
                if let Some(route) = route_selection {
                    self.select_route(Some(route.clone()));
                } else if let Some(deferred) = deferred {
                    self.select_route(deferred.requested);
                } else if *id != 0
                    || self.model.as_ref() != Some(model)
                    || provider_name
                        .as_ref()
                        .is_some_and(|provider| self.provider_name.as_ref() != Some(provider))
                {
                    // Id 0 with the same model and provider reaches this client from
                    // a turn only: a serving refresh or an automatic account failover.
                    // Neither is a choice, so the assigned route stays. A reply to a
                    // request this client does not track is one it cannot explain.
                    self.selected_route = None;
                }
                self.apply_model_changed(
                    model.clone(),
                    provider_name.clone(),
                    reasoning_effort.clone(),
                );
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
