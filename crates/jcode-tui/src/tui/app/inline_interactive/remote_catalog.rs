// Purpose: Replace, persist and hydrate snapshots and generate fallback routes.
// Invariants: Validate cache origin, size, age and contents before use and avoid local hydration on SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// └── crates/jcode-tui/src/tui/connection.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_catalog_updates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
use super::*;

pub(super) fn remote_model_catalog_cache_path() -> Option<std::path::PathBuf> {
    if crate::tui::is_ssh_remote() {
        return None;
    }
    crate::storage::app_config_dir()
        .ok()
        .map(|dir| dir.join(REMOTE_MODEL_CATALOG_CACHE_FILE))
}

pub(super) fn remote_model_catalog_cache_origin() -> String {
    crate::server::socket_path().to_string_lossy().into_owned()
}

pub(super) fn remote_model_catalog_cache_is_fresh(
    cache: &RemoteModelCatalogCache,
    now: u64,
) -> bool {
    cache.observed_at_unix_secs <= now.saturating_add(5 * 60)
        && now.saturating_sub(cache.observed_at_unix_secs)
            <= REMOTE_MODEL_CATALOG_CACHE_MAX_AGE_SECS
}

impl App {
    pub(in crate::tui::app) fn remote_model_catalog_snapshot(
        &self,
    ) -> jcode_provider_core::ModelCatalogSnapshot {
        jcode_provider_core::ModelCatalogSnapshot::new(
            self.remote_provider_name.clone(),
            self.remote_provider_model.clone(),
            self.remote_available_entries.clone(),
            self.remote_model_options.clone(),
        )
    }

    pub(in crate::tui::app) fn replace_remote_model_catalog_snapshot(
        &mut self,
        snapshot: jcode_provider_core::ModelCatalogSnapshot,
    ) -> CatalogReplaceOutcome {
        if !snapshot.model_routes.is_empty() {
            jcode_provider_core::register_copilot_route_metadata(&snapshot.model_routes);
            self.remote_model_routes_stale = false;
        }
        let mut provider_meta_changed = false;
        let mut provider_name_changed = false;
        if let Some(name) = snapshot.provider_name
            && self.remote_provider_name.as_deref() != Some(name.as_str())
        {
            self.remote_available_service_tiers = None;
            self.remote_provider_name = Some(name);
            provider_meta_changed = true;
            provider_name_changed = true;
        }
        if let Some(model) = snapshot.provider_model
            && self.remote_provider_model.as_deref() != Some(model.as_str())
        {
            self.update_context_limit_for_model(&model, None);
            self.remote_available_service_tiers = None;
            self.remote_provider_model = Some(model);
            provider_meta_changed = true;
        }
        // A names-only snapshot (models without route expansion) arrives when the
        // server downgrades an oversized AvailableModelsUpdated frame. Keep the
        // previously known detailed routes in that case; the picker synthesizes
        // fallback routes for any newly appearing models. If the provider
        // identity changed, the old routes are stale and must be dropped.
        //
        // A snapshot with neither names nor routes means "catalog not ready"
        // (History ships without names when the server's catalog build would
        // delay first paint; `GetModelCatalog` fills it in right after). It
        // must not wipe the catalog this client already knows.
        let catalog_absent =
            snapshot.model_routes.is_empty() && snapshot.available_models.is_empty();
        if provider_meta_changed {
            self.remote_serverless_account_confirmed = false;
            self.serving_route = None;
        }
        if catalog_absent && !provider_name_changed {
            if provider_meta_changed {
                self.invalidate_model_picker_cache();
            }
            return CatalogReplaceOutcome {
                provider_meta_changed,
                catalog_changed: provider_meta_changed,
            };
        }
        let names_only = snapshot.model_routes.is_empty() && !snapshot.available_models.is_empty();
        let replace_routes = !names_only || provider_name_changed;
        // Shared-server bus chatter rebroadcasts the catalog frequently (every
        // session's refresh fans out to every connected client). When nothing
        // actually changed, skip the invalidation entirely: invalidating here
        // forces a picker-cache rebuild, an ~100KB cache rewrite to disk, and a
        // full-frame redraw on every idle client, which starves the input line.
        let catalog_changed = provider_meta_changed
            || self.remote_available_entries != snapshot.available_models
            || (replace_routes && self.remote_model_options != snapshot.model_routes);
        if !catalog_changed {
            return CatalogReplaceOutcome {
                provider_meta_changed,
                catalog_changed,
            };
        }
        self.remote_available_entries = snapshot.available_models;
        if replace_routes {
            super::super::register_remote_chatgpt_web_reasoning(&snapshot.model_routes);
            self.remote_model_options = snapshot.model_routes;
        }
        if let Some(model) = self.remote_provider_model.clone() {
            self.update_context_limit_for_model(&model, None);
        }
        self.invalidate_model_picker_cache();
        CatalogReplaceOutcome {
            provider_meta_changed,
            catalog_changed,
        }
    }

    /// Ensure every advertised remote model has at least one picker route.
    ///
    /// Detailed route expansion can lag behind the model-name catalog (stale
    /// disk cache, names-only catalog updates). Without this, newly released
    /// models are invisible in the picker even though the server lists them.
    ///
    /// A model also needs re-synthesis when its persisted routes predate an
    /// auth method: an older session may have baked an OAuth-only fallback
    /// route into the cache, which would otherwise permanently hide the
    /// API-key route for that model.
    pub(super) fn extend_remote_routes_for_uncovered_models(
        &self,
        routes: &mut Vec<crate::provider::ModelRoute>,
    ) {
        if !self.is_remote {
            return;
        }
        Self::extend_remote_routes_for_uncovered_models_static(
            self.remote_provider_name.as_deref(),
            &self.remote_available_entries,
            routes,
        );
    }

    pub(super) fn extend_remote_routes_for_uncovered_models_static(
        remote_provider_name: Option<&str>,
        remote_available_entries: &[String],
        routes: &mut Vec<crate::provider::ModelRoute>,
    ) {
        if !crate::tui::is_ssh_remote() {
            crate::provider::extend_model_picker_routes(
                remote_provider_name,
                remote_available_entries,
                routes,
            );
        }
    }

    fn hydrate_remote_model_catalog_snapshot(
        &mut self,
        snapshot: jcode_provider_core::ModelCatalogSnapshot,
    ) -> bool {
        if !snapshot.has_routes() {
            return false;
        }

        if self.remote_provider_name.is_none() {
            self.remote_provider_name = snapshot.provider_name;
        }
        if self.remote_provider_model.is_none() {
            self.remote_provider_model = snapshot.provider_model;
        }
        if self.remote_available_entries.is_empty() {
            self.remote_available_entries = snapshot.available_models;
        }
        jcode_provider_core::register_copilot_route_metadata(&snapshot.model_routes);
        super::super::register_remote_chatgpt_web_reasoning(&snapshot.model_routes);
        self.remote_model_options = snapshot.model_routes;
        self.invalidate_model_picker_cache();
        true
    }

    pub(in crate::tui::app) fn persist_remote_model_catalog_cache(&self) {
        if crate::tui::is_ssh_remote() || !self.is_remote || self.remote_model_options.is_empty() {
            return;
        }

        let mut snapshot = self.remote_model_catalog_snapshot();
        // Never persist placeholder routes; see
        // inline_interactive_placeholder_routes.rs.
        snapshot
            .model_routes
            .retain(|route| !placeholder_routes::is_placeholder_route_method(&route.api_method));
        if snapshot.model_routes.is_empty() {
            return;
        }
        if !remote_model_catalog_snapshot_is_safe(&snapshot) {
            crate::logging::warn("Refusing to persist an invalid remote model catalog");
            return;
        }

        let Some(path) = remote_model_catalog_cache_path() else {
            return;
        };
        let cache = RemoteModelCatalogCache {
            version: REMOTE_MODEL_CATALOG_CACHE_VERSION,
            origin: remote_model_catalog_cache_origin(),
            snapshot,
            observed_at_unix_secs: remote_model_catalog_observed_at_unix_secs(),
        };
        if let Err(error) = crate::storage::write_json(&path, &cache) {
            crate::logging::warn(&format!(
                "Failed to persist remote model catalog cache {}: {}",
                path.display(),
                error
            ));
        }
    }

    pub(super) fn hydrate_remote_model_catalog_cache(&mut self) -> bool {
        if crate::tui::is_ssh_remote() || !self.is_remote || !self.remote_model_options.is_empty() {
            return false;
        }

        let Some(path) = remote_model_catalog_cache_path() else {
            return false;
        };
        if std::fs::metadata(&path)
            .ok()
            .is_some_and(|metadata| metadata.len() > REMOTE_MODEL_CATALOG_CACHE_MAX_BYTES)
        {
            crate::logging::warn(&format!(
                "Ignoring oversized remote model catalog cache {}",
                path.display()
            ));
            return false;
        }
        let Ok(cache) = crate::storage::read_json::<RemoteModelCatalogCache>(&path) else {
            return false;
        };
        if cache.version != REMOTE_MODEL_CATALOG_CACHE_VERSION
            || cache.origin != remote_model_catalog_cache_origin()
            || !remote_model_catalog_cache_is_fresh(
                &cache,
                remote_model_catalog_observed_at_unix_secs(),
            )
            || !remote_model_catalog_snapshot_is_safe(&cache.snapshot)
        {
            return false;
        }

        self.hydrate_remote_model_catalog_snapshot(cache.snapshot)
    }

    pub(in crate::tui::app) fn invalidate_model_picker_cache(&mut self) {
        self.model_picker_cache = None;
        self.model_picker_catalog_revision = self.model_picker_catalog_revision.wrapping_add(1);
        self.pending_model_picker_load = None;
        self.model_picker_load_request_id = self.model_picker_load_request_id.wrapping_add(1);
    }

    pub(in crate::tui::app) fn build_remote_model_routes_fallback(
        &self,
    ) -> Vec<crate::provider::ModelRoute> {
        if crate::tui::is_ssh_remote() {
            return self.build_remote_model_routes_lightweight_fallback(
                self.remote_provider_model.as_deref().unwrap_or("unknown"),
            );
        }
        crate::provider::remote_model_routes_fallback(
            self.remote_provider_name.as_deref(),
            &self.remote_available_entries,
        )
    }

    pub(super) fn build_remote_model_routes_lightweight_fallback(
        &self,
        current_model: &str,
    ) -> Vec<crate::provider::ModelRoute> {
        crate::provider::remote_model_routes_lightweight_fallback(
            self.remote_provider_name.as_deref(),
            &self.remote_available_entries,
            current_model,
        )
    }
}
