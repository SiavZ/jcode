// Purpose: Throttle model and endpoint refreshes and publish material changes to the picker.
// Invariants: Reserve work before spawning and release both local and global endpoint reservations on exit.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// └── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
use super::*;

pub(super) fn models_fingerprint(models: &[ModelInfo]) -> String {
    serde_json::to_string(models).unwrap_or_else(|_| String::new())
}

fn endpoints_fingerprint(endpoints: &[EndpointInfo]) -> String {
    serde_json::to_string(endpoints).unwrap_or_else(|_| String::new())
}

static GLOBAL_ENDPOINT_REFRESH: OnceLock<Mutex<EndpointRefreshTracker>> = OnceLock::new();

fn global_endpoint_refresh() -> &'static Mutex<EndpointRefreshTracker> {
    GLOBAL_ENDPOINT_REFRESH.get_or_init(|| Mutex::new(EndpointRefreshTracker::default()))
}

impl OpenRouterProvider {
    pub(super) fn should_background_refresh_model_catalog(&self, cache_age_secs: u64) -> bool {
        if cache_age_secs < MODEL_CATALOG_SOFT_REFRESH_SECS {
            return false;
        }

        let Some(now) = current_unix_secs() else {
            return false;
        };

        let Ok(state) = self.model_catalog_refresh.lock() else {
            return false;
        };

        if state.in_flight {
            return false;
        }

        state
            .last_attempt_unix
            .map(|last| now.saturating_sub(last) >= MODEL_CATALOG_REFRESH_RETRY_SECS)
            .unwrap_or(true)
    }

    pub(super) fn begin_background_model_catalog_refresh(&self) -> bool {
        let Some(now) = current_unix_secs() else {
            return false;
        };

        let Ok(mut state) = self.model_catalog_refresh.lock() else {
            return false;
        };

        if state.in_flight {
            return false;
        }

        if let Some(last) = state.last_attempt_unix
            && now.saturating_sub(last) < MODEL_CATALOG_REFRESH_RETRY_SECS
        {
            return false;
        }

        state.in_flight = true;
        state.last_attempt_unix = Some(now);
        true
    }

    pub(super) fn finish_background_model_catalog_refresh(
        refresh_state: &Arc<Mutex<ModelCatalogRefreshState>>,
    ) {
        if let Ok(mut state) = refresh_state.lock() {
            state.in_flight = false;
        }
    }

    fn begin_background_endpoint_refresh(&self, model: &str) -> bool {
        let Some(now) = current_unix_secs() else {
            return false;
        };

        let Ok(mut state) = self.endpoint_refresh.lock() else {
            return false;
        };
        let Ok(mut global_state) = global_endpoint_refresh().lock() else {
            return false;
        };

        if state.in_flight.contains(model) {
            return false;
        }
        if global_state.in_flight.len() >= MAX_BACKGROUND_ENDPOINT_REFRESHES {
            return false;
        }
        if global_state.in_flight.contains(model) {
            return false;
        }

        if let Some(last) = state.last_attempt_unix.get(model)
            && now.saturating_sub(*last) < MODEL_CATALOG_REFRESH_RETRY_SECS
        {
            return false;
        }
        if let Some(last) = global_state.last_attempt_unix.get(model)
            && now.saturating_sub(*last) < MODEL_CATALOG_REFRESH_RETRY_SECS
        {
            return false;
        }

        state.in_flight.insert(model.to_string());
        state.last_attempt_unix.insert(model.to_string(), now);
        global_state.in_flight.insert(model.to_string());
        global_state
            .last_attempt_unix
            .insert(model.to_string(), now);
        true
    }

    fn finish_background_endpoint_refresh(
        refresh_state: &Arc<Mutex<EndpointRefreshTracker>>,
        model: &str,
    ) {
        if let Ok(mut state) = refresh_state.lock() {
            state.in_flight.remove(model);
        }
        if let Ok(mut global_state) = global_endpoint_refresh().lock() {
            global_state.in_flight.remove(model);
        }
    }

    pub(super) fn maybe_schedule_endpoint_refresh(
        &self,
        model: &str,
        cache_age_secs: Option<u64>,
        context: &'static str,
        notify_models_updated: bool,
    ) -> bool {
        if !self.supports_provider_features || !self.supports_model_catalog {
            return false;
        }

        if matches!(cache_age_secs, Some(age) if age < ENDPOINTS_CACHE_TTL_SECS) {
            return false;
        }

        if !self.begin_background_endpoint_refresh(model) {
            return false;
        }

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            Self::finish_background_endpoint_refresh(&self.endpoint_refresh, model);
            return false;
        };

        let client = self.client.clone();
        let api_base = self.api_base.clone();
        let auth = self.auth.clone();
        let model_name = model.to_string();
        let refresh_state = Arc::clone(&self.endpoint_refresh);
        let endpoints_cache = Arc::clone(&self.endpoints_cache);
        let previous_fingerprint = self.cached_endpoints_fingerprint(model);

        handle.spawn(async move {
            let provider = OpenRouterProvider {
                client,
                model: Arc::new(RwLock::new(model_name.clone())),
                reasoning_effort: Arc::new(RwLock::new(None)),
                api_base,
                auth,
                supports_provider_features: true,
                supports_model_catalog: true,
                profile_id: None,
                builtin_azure: false,
                reasoning_effort_support: None,
                disable_reasoning_heuristics: false,
                static_reasoning_config: HashMap::new(),
                max_tokens: None,
                extra_body: None,
                thinking_prefill_seed: None,
                thinking_prefill_name: None,
                thinking_prefill_non_kimi: false,
                static_models: Vec::new(),
                static_model_config: HashMap::new(),
                static_context_limits: HashMap::new(),
                static_image_input_support: HashMap::new(),
                send_openrouter_headers: true,
                conversation_id: new_conversation_id(),
                cache_session_id: Mutex::new(None),
                models_cache: Arc::new(RwLock::new(ModelsCache::default())),
                model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
                provider_routing: Arc::new(RwLock::new(ProviderRouting::default())),
                provider_pin: Arc::new(Mutex::new(None)),
                endpoints_cache,
                endpoint_refresh: Arc::clone(&refresh_state),
            };

            match provider.fetch_endpoints(&model_name).await {
                Ok(endpoints) => {
                    let updated = endpoints_fingerprint(&endpoints) != previous_fingerprint;
                    if notify_models_updated && updated {
                        jcode_base::logging::info(&format!(
                            "Refreshed OpenRouter endpoint providers in background ({}): {} via {} providers",
                            context,
                            model_name,
                            endpoints.len()
                        ));
                        jcode_base::bus::Bus::global().publish_models_updated();
                    } else if updated {
                        jcode_base::logging::info(&format!(
                            "Refreshed OpenRouter endpoint providers in background without broadcast ({}): {} via {} providers",
                            context,
                            model_name,
                            endpoints.len()
                        ));
                    } else {
                        jcode_base::logging::info(&format!(
                            "OpenRouter endpoint refresh produced no material change ({}): {}",
                            context, model_name
                        ));
                    }
                }
                Err(error) => jcode_base::logging::info(&format!(
                    "Failed to refresh OpenRouter endpoint providers in background ({}): {} ({})",
                    context, model_name, error
                )),
            }

            OpenRouterProvider::finish_background_endpoint_refresh(&refresh_state, &model_name);
        });

        true
    }

    pub(super) fn maybe_schedule_model_catalog_refresh(
        &self,
        cache_age_secs: u64,
        context: &'static str,
    ) {
        if !self.should_background_refresh_model_catalog(cache_age_secs)
            || !self.begin_background_model_catalog_refresh()
        {
            return;
        }

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            Self::finish_background_model_catalog_refresh(&self.model_catalog_refresh);
            return;
        };

        let client = self.client.clone();
        let api_base = self.api_base.clone();
        let Ok(auth) = (self.auth)() else {
            Self::finish_background_model_catalog_refresh(&self.model_catalog_refresh);
            return;
        };
        let models_cache = Arc::clone(&self.models_cache);
        let refresh_state = Arc::clone(&self.model_catalog_refresh);
        let previous_fingerprint = self.cached_model_catalog_fingerprint();
        let ns = self.foreground_cache_namespace();
        handle.spawn(async move {
            match fetch_models_from_api(client, api_base, auth, models_cache, ns).await {
                Ok(models) => {
                    let updated = models_fingerprint(&models) != previous_fingerprint;
                    if updated {
                        jcode_base::logging::info(&format!(
                            "Refreshed OpenRouter model catalog in background ({}): {} models",
                            context,
                            models.len()
                        ));
                        jcode_base::bus::Bus::global().publish_models_updated();
                    } else {
                        jcode_base::logging::info(&format!(
                            "OpenRouter model catalog refresh produced no material change ({}): {} models",
                            context,
                            models.len()
                        ));
                    }
                }
                Err(e) => jcode_base::logging::info(&format!(
                    "Failed to refresh OpenRouter model catalog in background ({}): {}",
                    context, e
                )),
            }
            OpenRouterProvider::finish_background_model_catalog_refresh(&refresh_state);
        });
    }

    pub fn maybe_schedule_endpoint_refresh_for_display(
        &self,
        model: &str,
        cache_age_secs: Option<u64>,
        context: &'static str,
    ) -> bool {
        self.maybe_schedule_endpoint_refresh(model, cache_age_secs, context, false)
    }

    fn cached_model_catalog_fingerprint(&self) -> String {
        if let Ok(cache) = self.models_cache.try_read()
            && cache.fetched
        {
            return models_fingerprint(&cache.models);
        }
        if let Some(cache_entry) = self.load_usable_model_disk_cache_entry() {
            return models_fingerprint(&cache_entry.models);
        }
        String::new()
    }

    fn cached_endpoints_fingerprint(&self, model: &str) -> String {
        if let Some(endpoints) = load_endpoints_disk_cache(model) {
            return endpoints_fingerprint(&endpoints);
        }
        if let Ok(cache) = self.endpoints_cache.try_read()
            && let Some((_, endpoints)) = cache.get(model)
        {
            return endpoints_fingerprint(endpoints);
        }
        String::new()
    }
}
