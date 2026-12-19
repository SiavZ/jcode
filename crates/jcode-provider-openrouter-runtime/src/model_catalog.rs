// Purpose: Load and refresh model catalogs, select display entries and resolve pricing and caching support.
// Invariants: Release read guards before fetching and retain user-declared models when merging a live listing.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_pricing_deadlock_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
use super::*;

impl OpenRouterProvider {
    /// Replace the stale built-in placeholder (`DEFAULT_MODEL`) with the newest
    /// flagship the live OpenRouter catalog serves, using the same ranking as
    /// post-login selection. Only real OpenRouter is affected: custom
    /// OpenAI-compatible endpoints and profiles keep their own defaults, and a
    /// model the user, env or session already chose is never touched.
    pub(crate) fn promote_placeholder_default_model(&self, catalog: &[ModelInfo]) {
        if !self.supports_provider_features
            || self.profile_id.is_some()
            || jcode_env::var_os("JCODE_OPENROUTER_MODEL").is_some()
        {
            return;
        }
        let ids: Vec<&str> = catalog.iter().map(|model| model.id.as_str()).collect();
        let Some(best) = select_promoted_default(&self.model_snapshot(), &ids) else {
            return;
        };
        if let Ok(mut current) = self.model.try_write()
            && current.as_str() == DEFAULT_MODEL
        {
            jcode_base::logging::info(&format!(
                "OpenRouter default model {DEFAULT_MODEL} -> {best} (newest flagship in live catalog)"
            ));
            *current = best;
        }
    }

    /// Fetch available models from OpenRouter API (with disk caching)
    pub async fn fetch_models(&self) -> Result<Vec<ModelInfo>> {
        if !self.supports_model_catalog {
            return Ok(Vec::new());
        }

        // Check in-memory cache first
        {
            let cache = self.models_cache.read().await;
            if cache.fetched {
                if let Some(cached_at) = cache
                    .cached_at
                    .and_then(|t| current_unix_secs().map(|now| now.saturating_sub(t)))
                {
                    self.maybe_schedule_model_catalog_refresh(cached_at, "memory cache");
                }
                return Ok(cache.models.clone());
            }
        }

        // Check disk cache
        if let Some(cache_entry) = self.load_usable_model_disk_cache_entry() {
            let cache_age = current_unix_secs()
                .map(|now| now.saturating_sub(cache_entry.cached_at))
                .unwrap_or(0);
            let mut cache = self.models_cache.write().await;
            cache.models = cache_entry.models.clone();
            cache.fetched = true;
            cache.cached_at = Some(cache_entry.cached_at);
            drop(cache);
            self.maybe_schedule_model_catalog_refresh(cache_age, "disk cache");
            return Ok(cache_entry.models);
        }

        fetch_models_from_api(
            self.client.clone(),
            self.api_base.clone(),
            (self.auth)()?,
            Arc::clone(&self.models_cache),
            self.foreground_cache_namespace(),
        )
        .await
    }

    /// Force refresh the models cache from API
    pub async fn refresh_models(&self) -> Result<Vec<ModelInfo>> {
        if !self.supports_model_catalog {
            return Ok(Vec::new());
        }

        fetch_models_from_api(
            self.client.clone(),
            self.api_base.clone(),
            (self.auth)()?,
            Arc::clone(&self.models_cache),
            self.foreground_cache_namespace(),
        )
        .await
    }

    /// Get context length for a model
    pub async fn context_length_for_model(&self, model_id: &str) -> Option<u64> {
        if let Ok(models) = self.fetch_models().await {
            models
                .iter()
                .find(|m| m.id == model_id)
                .and_then(|m| m.context_length)
        } else {
            None
        }
    }

    pub(super) async fn model_pricing(&self, model_id: &str) -> Option<ModelPricing> {
        // Scope the read guard: `fetch_models()` below takes a write guard on the
        // same `RwLock`, and tokio's writers block new/holding readers, so holding
        // this guard across the fetch deadlocks on a cold catalog (issue #649).
        {
            let cache = self.models_cache.read().await;
            if cache.fetched
                && let Some(model) = cache.models.iter().find(|m| m.id == model_id)
            {
                return Some(model.pricing.clone());
            }
        }

        if let Some(cache_entry) = self.load_usable_model_disk_cache_entry() {
            let models = cache_entry.models;
            let pricing = models
                .iter()
                .find(|m| m.id == model_id)
                .map(|m| m.pricing.clone());
            if pricing.is_some() {
                if let Ok(mut cache) = self.models_cache.try_write() {
                    cache.models = models;
                    cache.fetched = true;
                }
                return pricing;
            }
        }

        if let Ok(models) = self.fetch_models().await
            && let Some(model) = models.iter().find(|m| m.id == model_id)
        {
            return Some(model.pricing.clone());
        }

        None
    }

    pub(super) async fn model_supports_cache(&self, model_id: &str) -> bool {
        // Check model-level pricing first
        if let Some(pricing) = self.model_pricing(model_id).await {
            let has_cache_read = pricing
                .input_cache_read
                .as_deref()
                .is_some_and(|v| v.parse::<f64>().is_ok_and(|price| price > 0.0));
            let has_cache_write = pricing
                .input_cache_write
                .as_deref()
                .is_some_and(|v| v.parse::<f64>().is_ok_and(|price| price > 0.0));
            if has_cache_read || has_cache_write {
                return true;
            }
        }

        // Check per-provider endpoint data (any provider supporting cache is enough)
        let endpoints = self.cached_endpoints(model_id);
        if let Some(endpoints) = endpoints {
            return endpoints.iter().any(|e| {
                e.supports_implicit_caching == Some(true)
                    || e.pricing
                        .input_cache_read
                        .as_deref()
                        .is_some_and(|v| v.parse::<f64>().is_ok_and(|price| price > 0.0))
            });
        }

        false
    }

    pub(super) fn display_models(&self) -> Vec<String> {
        let finalize = |models: Vec<String>| self.filter_profile_chat_supported_models(models);
        let with_current_model = |mut models: Vec<String>| {
            let current = self.current_model_id();
            if !current.trim().is_empty() && !models.iter().any(|model| model == &current) {
                models.insert(0, current);
            }
            models
        };

        let should_merge_static_models = self.should_merge_static_models_with_live_catalog();
        let merge_static_models = |mut models: Vec<String>| {
            if !should_merge_static_models {
                return with_current_model(models);
            }
            for model in &self.static_models {
                if !model.trim().is_empty() && !models.iter().any(|existing| existing == model) {
                    models.push(model.clone());
                }
            }
            with_current_model(models)
        };

        if !self.supports_model_catalog {
            if !self.static_models.is_empty() {
                return finalize(with_current_model(self.static_models.clone()));
            }
            let model = self.current_model_id();
            return finalize(if model.trim().is_empty() {
                Vec::new()
            } else {
                vec![model]
            });
        }

        if let Ok(cache) = self.models_cache.try_read()
            && cache.fetched
            && !cache.models.is_empty()
        {
            if let Some(cache_age) = cache
                .cached_at
                .and_then(|cached_at| current_unix_secs().map(|now| now.saturating_sub(cached_at)))
            {
                self.maybe_schedule_model_catalog_refresh(cache_age, "display memory cache");
            }
            return finalize(merge_static_models(
                cache.models.iter().map(|m| m.id.clone()).collect(),
            ));
        }

        if let Some(cache_entry) = self.load_usable_model_disk_cache_entry() {
            let cache_age = current_unix_secs()
                .map(|now| now.saturating_sub(cache_entry.cached_at))
                .unwrap_or(0);
            if let Ok(mut cache) = self.models_cache.try_write() {
                cache.models = cache_entry.models.clone();
                cache.fetched = true;
                cache.cached_at = Some(cache_entry.cached_at);
            }
            self.maybe_schedule_model_catalog_refresh(cache_age, "display disk cache");
            return finalize(merge_static_models(
                cache_entry.models.into_iter().map(|m| m.id).collect(),
            ));
        }

        // No memory or disk catalog yet. This commonly happens immediately after
        // adding a new OpenAI-compatible endpoint from `/login`: the provider is
        // hot-initialized, but the picker may render before the post-auth
        // prefetch has completed. Make the picker path self-healing by starting
        // the first `/models` fetch here, then return the best immediate
        // fallback. The background refresh publishes ModelsUpdated, which
        // invalidates/reopens the picker with the newly discovered models.
        self.maybe_schedule_model_catalog_refresh(u64::MAX, "display cache miss");

        if !self.static_models.is_empty() {
            return finalize(with_current_model(self.static_models.clone()));
        }

        let model = self.current_model_id();
        finalize(if model.trim().is_empty() {
            Vec::new()
        } else {
            vec![model]
        })
    }
}
