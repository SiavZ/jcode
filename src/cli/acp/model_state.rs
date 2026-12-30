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
fn is_claude_code(route: &crate::provider::RouteSelection) -> bool {
    use crate::provider::ModelRouteApiMethod;
    matches!(
        ModelRouteApiMethod::parse(&route.api_method),
        ModelRouteApiMethod::ClaudeCode { .. }
    )
}
impl SessionUiState {
    /// The daemon says what the session is on; `None` says nothing. A model or
    /// provider it was not on ends the selected route. True for another provider.
    pub(super) fn name_model(&mut self, provider: Option<String>, model: Option<String>) -> bool {
        let provider_changed = provider
            .as_ref()
            .is_some_and(|provider| self.provider_name.as_ref() != Some(provider));
        let model = model.filter(|model| provider_changed || self.model.as_ref() != Some(model));
        let left = if provider_changed || model.is_some() {
            self.selected_route.take()
        } else {
            None
        };
        self.provider_name = provider.or(self.provider_name.take());
        self.model = model.or(self.model.take());
        self.keep_claude_route(left);
        provider_changed
    }
    /// Record the route the session is on, and its account when it is a Claude Code one.
    pub(super) fn select_route(&mut self, selection: Option<crate::provider::RouteSelection>) {
        if let Some(selection) = &selection
            && is_claude_code(selection)
        {
            self.claude_code_method = Some(selection.api_method.clone());
        }
        self.selected_route = selection;
    }
    pub(super) fn on_claude_code(&self) -> bool {
        self.provider_name.as_deref().is_some_and(|provider| {
            provider.eq_ignore_ascii_case("Claude Code")
                || provider.eq_ignore_ascii_case("claude-code")
        })
    }
    /// Take the session's Claude Code account from a daemon snapshot. A selected
    /// route already names its account, and a failover must not replace that.
    pub(super) fn adopt_accounts(&mut self, accounts: &[crate::protocol::SessionAccountInfo]) {
        if let (None, Some(account)) = (
            &self.selected_route,
            accounts.iter().find(|a| a.provider == "claude-code"),
        ) {
            self.assign_account(account.home.as_deref().unwrap_or(account));
        }
    }
    /// The Claude Code account assigned to the session. An unpinned session follows
    /// the default login, whatever that is called. Ends a route of another account.
    fn assign_account(&mut self, account: &crate::protocol::SessionAccountInfo) {
        let method = account.label.as_deref().map(|label| {
            crate::provider::claude_code_api_method((!account.is_default).then_some(label))
        });
        self.selected_route = self
            .selected_route
            .take()
            .filter(|route| !is_claude_code(route) || Some(&route.api_method) == method.as_ref());
        self.claude_code_method = method.filter(|_| account.pinned);
    }
    /// Keep the route `old` held on a daemon that went away: the account the next
    /// daemon restored may be a failover's, not a choice. Returns the newest change
    /// still queued on the old daemon, which the next one was never asked for.
    pub(super) fn inherit_route(&mut self, old: &Self) -> Option<String> {
        if self.model == old.model && self.provider_name == old.provider_name {
            self.claude_code_method = old.claude_code_method.clone();
            if !self
                .selected_route
                .iter()
                .chain(&old.selected_route)
                .any(|route| route.api_method.starts_with("openai-compatible:"))
            {
                self.selected_route = old.selected_route.clone();
            }
        } else {
            self.keep_claude_route(old.selected_route.clone());
        }
        let queued = old.pending_routes.last_key_value();
        queued.map(|(_, queued)| queued.value.clone())
    }
    /// A named Claude Code account outlives a report that names only the provider
    /// and the route's own model: that cannot tell the account from the default.
    fn keep_claude_route(&mut self, previous: Option<crate::provider::RouteSelection>) {
        if self.selected_route.is_none()
            && self.on_claude_code()
            && let Some(route) = previous
            && route.api_method.starts_with("claude-code:")
            && Some(&route.model) == self.model.as_ref()
        {
            self.select_route(Some(route));
        }
    }
    pub(super) fn apply_model_event(&mut self, event: &ServerEvent) -> bool {
        match event {
            ServerEvent::SessionAccountChanged {
                provider,
                label,
                pinned,
                is_default,
                home,
                ..
            } if provider == "claude-code" => {
                // A failover's backup is not the choice; the account it stands in for is.
                let account = home.as_deref().cloned().unwrap_or_else(|| {
                    crate::protocol::SessionAccountInfo {
                        provider: provider.clone(),
                        label: label.clone(),
                        pinned: *pinned,
                        is_default: *is_default,
                        home: None,
                    }
                });
                self.assign_account(&account);
                self.on_claude_code()
            }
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
                if *id == 0 {
                    self.name_model(provider_name.clone(), Some(model.clone()));
                } else {
                    self.confirmed_model_request = *id;
                    // The daemon answers in order, so an older queued change is settled.
                    self.pending_routes.retain(|request, _| request > id);
                }
                if let Some(route) = route_selection {
                    self.select_route(Some(route.clone()));
                } else if let Some(pending) = pending {
                    self.select_route(pending.requested);
                } else if *id != 0 {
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
