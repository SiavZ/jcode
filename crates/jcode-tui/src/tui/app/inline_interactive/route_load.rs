// Purpose: Schedule route construction and poll completed work on the UI thread.
// Invariants: Check the current signature before installing results and preserve selected agent scope.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
use super::*;

impl App {
    pub(super) fn open_loading_model_picker(&mut self, current_model: &str) {
        // A model entry can be selected, saved as a default or converted to an
        // agent override. Render the loading message without creating one.
        let mut entries = Vec::new();
        if current_model.trim() != "unknown"
            && jcode_provider_core::is_listable_model_name(current_model)
        {
            entries.push(PickerEntry {
                name: current_model.to_string(),
                options: vec![PickerOption {
                    provider: self.provider.name().to_string(),
                    api_method: "current".to_string(),
                    available: true,
                    detail: "updating model list…".to_string(),
                    estimated_reference_cost_micros: None,
                }],
                action: PickerAction::Model,
                selected_option: 0,
                is_current: true,
                is_default: false,
                is_favorite: false,
                recommended: false,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            });
        }
        self.inline_view_state = None;
        self.inline_interactive_state = Some(InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entries.len()).collect(),
            entries,
            selected: 0,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        });
        self.set_status_notice("Updating model list…");
    }

    pub(super) fn start_model_picker_route_load(
        &mut self,
        signature: ModelPickerCacheSignature,
        picker_started: std::time::Instant,
    ) {
        let provider = self.provider.clone();
        self.start_model_picker_route_load_with(signature, picker_started, move || {
            provider.model_routes()
        });
    }

    /// Run an arbitrary route builder off the UI thread and deliver the result
    /// through the pending-load channel polled by `poll_model_picker_load`.
    pub(super) fn start_model_picker_route_load_with(
        &mut self,
        signature: ModelPickerCacheSignature,
        picker_started: std::time::Instant,
        build_routes: impl FnOnce() -> Vec<crate::provider::ModelRoute> + Send + 'static,
    ) {
        self.start_model_picker_route_load_inner(signature, picker_started, false, build_routes);
    }

    /// Build routes AND the full picker entry list off the UI thread. Only
    /// cheap state application happens on the UI thread when it lands.
    pub(super) fn start_model_picker_route_load_inner(
        &mut self,
        signature: ModelPickerCacheSignature,
        picker_started: std::time::Instant,
        store_remote_routes: bool,
        build_routes: impl FnOnce() -> Vec<crate::provider::ModelRoute> + Send + 'static,
    ) {
        self.model_picker_load_request_id = self.model_picker_load_request_id.wrapping_add(1);
        let request_id = self.model_picker_load_request_id;
        let ctx = self.model_picker_build_context();
        let (tx, rx) = std::sync::mpsc::channel();
        let build = move || {
            let routes_started = std::time::Instant::now();
            let routes = build_routes();
            let routes_ms = routes_started.elapsed().as_millis();
            let outcome = Self::build_model_picker_entries(ctx, routes, routes_ms, picker_started);
            let _ = tx.send(Ok(ModelPickerRoutesResult { outcome }));
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(build);
        } else {
            std::thread::spawn(build);
        }

        self.pending_model_picker_load = Some(PendingModelPickerLoad {
            request_id,
            signature,
            picker_started,
            receiver: rx,
            store_remote_routes,
        });
    }

    pub(in crate::tui::app) fn poll_model_picker_load(&mut self) -> bool {
        // Rebuilding the list now would drop the open level step. The load
        // stays pending and lands once the user is back in the list.
        if let Some(step) = self
            .inline_interactive_state
            .as_mut()
            .and_then(|picker| picker.effort_step.as_mut())
        {
            step.parent_needs_refresh |= self.pending_model_picker_load.is_some();
            return false;
        }
        let Some(pending) = self.pending_model_picker_load.as_ref() else {
            return false;
        };

        let received = match pending.receiver.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending_model_picker_load = None;
                self.set_status_notice("Model list update failed");
                return true;
            }
        };

        let Some(pending) = self.pending_model_picker_load.take() else {
            return false;
        };
        if pending.request_id != self.model_picker_load_request_id {
            return false;
        }

        let current_model = if self.is_remote {
            self.remote_provider_model
                .clone()
                .unwrap_or_else(|| "unknown".to_string())
        } else {
            self.provider.model().to_string()
        };
        // UI preferences may be local, but provider defaults must not be.
        let remote_defaults = crate::config::Config::default();
        let config = if crate::tui::is_ssh_remote() {
            &remote_defaults
        } else {
            crate::config::config()
        };
        let config_default_model = config.provider.default_model.clone();
        let config_default_provider = config.provider.default_provider.clone();
        let current_effort = if self.is_remote {
            self.remote_reasoning_effort.clone()
        } else {
            self.provider.reasoning_effort()
        };
        let available_efforts = if self.is_remote {
            self.remote_available_efforts()
        } else {
            self.provider.available_efforts()
        };
        let config_default_model_for_resign = config_default_model.clone();
        let config_default_provider_for_resign = config_default_provider.clone();
        let current_effort_for_resign = current_effort.clone();
        let current_signature = self.model_picker_cache_signature(
            &current_model,
            config_default_model,
            config_default_provider,
            current_effort,
            &available_efforts,
        );
        if current_signature != pending.signature {
            return false;
        }

        match received {
            Ok(result) => {
                let agent_view = self
                    .inline_interactive_state
                    .as_ref()
                    .and_then(agent_models_picker_view);
                let picker_open = self
                    .inline_interactive_state
                    .as_ref()
                    .is_some_and(|picker| {
                        picker_is_runtime_model_picker(picker)
                            || picker.entries.iter().any(|entry| {
                                matches!(entry.action, PickerAction::SubagentModelChoice { .. })
                            })
                            || matches!(
                                agent_models_picker_view(picker),
                                Some(AgentModelsPickerView::Models(_))
                            )
                    });
                let routes = if picker_open {
                    self.apply_built_model_picker(pending.signature, result.outcome, true, true)
                } else {
                    // User dismissed the picker while it loaded. Keep the work
                    // as a warm cache, but do not pop the picker back open.
                    match result.outcome {
                        ModelPickerBuildOutcome::Built {
                            entries,
                            model_count,
                            routes,
                        } => {
                            if Self::should_cache_model_picker_entries(model_count, routes.len()) {
                                self.model_picker_cache = Some(ModelPickerCache {
                                    signature: pending.signature,
                                    entries,
                                    route_count: routes.len(),
                                    model_count,
                                });
                            }
                            routes
                        }
                        ModelPickerBuildOutcome::Empty => Vec::new(),
                    }
                };
                if let Some(AgentModelsPickerView::Models(target)) = agent_view {
                    self.configure_agent_model_picker(target);
                }
                if pending.store_remote_routes && !routes.is_empty() {
                    // Keep the normalized routes so the signature (which
                    // samples remote_model_options) stays stable, then
                    // re-sign the cache so the next open is a cache hit.
                    self.remote_model_options = routes;
                    let fresh_signature = self.model_picker_cache_signature(
                        &current_model,
                        config_default_model_for_resign,
                        config_default_provider_for_resign,
                        current_effort_for_resign,
                        &available_efforts,
                    );
                    if let Some(cache) = self.model_picker_cache.as_mut() {
                        cache.signature = fresh_signature;
                    }
                }
                if picker_open && self.inline_interactive_state.is_some() {
                    self.set_status_notice("Model list updated");
                }
                true
            }
            Err(error) => {
                self.set_status_notice(format!("Model list update failed: {}", error));
                true
            }
        }
    }

    pub(super) fn open_model_picker_with_routes(
        &mut self,
        cache_signature: ModelPickerCacheSignature,
        picker_started: std::time::Instant,
        routes: Vec<crate::provider::ModelRoute>,
        routes_ms: u128,
        preserve_input: bool,
        cache_entries: bool,
    ) -> Vec<crate::provider::ModelRoute> {
        let ctx = self.model_picker_build_context();
        let outcome = Self::build_model_picker_entries(ctx, routes, routes_ms, picker_started);
        self.apply_built_model_picker(cache_signature, outcome, preserve_input, cache_entries)
    }
}
