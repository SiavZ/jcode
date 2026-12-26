//! Purpose: Project daemon model catalog snapshots into ACP session state.
//! Invariants: Missing catalog fields preserve prior selections while explicit model changes clear stale routes.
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
    pub(super) fn apply_claude_account(&mut self, label: &str, is_default: bool) -> bool {
        if !matches!(
            self.provider_name.as_deref(),
            Some("Claude Code" | "claude-code")
        ) {
            return false;
        }
        let method = crate::provider::claude_code_api_method((!is_default).then_some(label));
        self.selected_route = self
            .available_model_routes
            .iter()
            .find(|route| Some(&route.model) == self.model.as_ref() && route.api_method == method)
            .map(crate::provider::RouteSelection::from_model_route)
            .or_else(|| {
                self.selected_route.take().filter(|route| {
                    Some(&route.model) == self.model.as_ref() && route.api_method == method
                })
            });
        true
    }

    // A provider-only snapshot cannot distinguish a named CLI instance from the default.
    pub(super) fn keep_claude_route(&mut self, previous: Option<crate::provider::RouteSelection>) {
        if self.selected_route.is_none()
            && matches!(
                self.provider_name.as_deref(),
                Some("Claude Code" | "claude-code")
            )
        {
            self.selected_route = previous.filter(|route| {
                route.api_method.starts_with("claude-code:")
                    && Some(&route.model) == self.model.as_ref()
            });
        }
    }

    pub(super) fn apply_model_event(&mut self, event: &ServerEvent) -> bool {
        match event {
            ServerEvent::SessionAccountChanged {
                provider,
                label: Some(label),
                is_default,
                ..
            } if provider == "claude-code" => self.apply_claude_account(label, *is_default),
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
                route_selection,
                error,
                reasoning_effort,
                ..
            } => {
                // A control wait can replay an older reply after a newer one. Zero is a daemon push.
                if *id != 0 && *id <= self.confirmed_model_request {
                    return false;
                }
                let pending = self.pending_routes.remove(id);
                if error.is_some() {
                    // Withdraw only this optimistic pick, keeping the last confirmed route.
                    return pending.is_some();
                }
                if *id != 0 {
                    self.confirmed_model_request = *id;
                    self.pending_routes.retain(|request, _| request > id);
                }
                let previous = self.selected_route.take();
                self.selected_route = route_selection.clone().or(pending);
                self.apply_model_changed(
                    model.clone(),
                    provider_name.clone(),
                    reasoning_effort.clone(),
                );
                if *id == 0 {
                    self.keep_claude_route(previous);
                }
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
