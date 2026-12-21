// Purpose: Capture account endpoints, seed cached metadata and refresh model choices before notifying waiters.
// Invariants: Keep user selections through discovery, preserve cached models on fetch failure and publish completion after initialization.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_metadata.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// └── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
use super::*;

impl CopilotApiProvider {
    pub fn new() -> Result<Self> {
        let endpoints = copilot_auth::CopilotEndpoints::load()?;
        let github_token = copilot_auth::load_github_token_with_endpoints(&endpoints)?;
        Ok(Self::new_with_endpoints(github_token, endpoints))
    }

    pub fn has_credentials() -> bool {
        copilot_auth::has_copilot_credentials()
    }

    fn env_premium_mode() -> u8 {
        match jcode_env::var("JCODE_COPILOT_PREMIUM").as_deref() {
            Ok("0") => PremiumMode::Zero as u8,
            Ok("1") => PremiumMode::OnePerSession as u8,
            _ => PremiumMode::Normal as u8,
        }
    }

    pub fn new_with_token(github_token: String) -> Result<Self> {
        let endpoints = copilot_auth::CopilotEndpoints::load()?;
        Ok(Self::new_with_endpoints(github_token, endpoints))
    }

    pub(super) fn new_with_endpoints(
        github_token: String,
        endpoints: copilot_auth::CopilotEndpoints,
    ) -> Self {
        let provider = Self {
            client: jcode_provider_core::shared_http_client(),
            endpoints,
            selection: Arc::new(RwLock::new(ModelSelection::from_env())),
            github_token,
            bearer_token: Arc::new(tokio::sync::RwLock::new(None)),
            catalog: Arc::new(RwLock::new(ModelCatalog::default())),
            session_id: Uuid::new_v4().to_string(),
            machine_id: Self::get_or_create_machine_id(),
            init_ready: Arc::new(tokio::sync::Notify::new()),
            init_done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            premium_mode: Arc::new(std::sync::atomic::AtomicU8::new(Self::env_premium_mode())),
            user_turn_count: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            reasoning_effort: Arc::new(RwLock::new(None)),
            model_efforts: Arc::new(RwLock::new(Default::default())),
            model_endpoints: Arc::new(RwLock::new(Default::default())),
            model_metadata: Arc::new(RwLock::new(Default::default())),
            created_at: std::time::Instant::now(),
        };
        provider.seed_cached_catalog();
        provider
    }

    /// An explicit choice (env pin, user or session) that catalog refreshes keep.
    pub(super) fn model_selected(&self) -> bool {
        matches!(
            *self.selection.read().unwrap_or_else(|p| p.into_inner()),
            ModelSelection::Pinned(_)
        )
    }

    pub(super) fn startup_prefetch_grace_ms() -> u64 {
        let Ok(value) = jcode_env::var("JCODE_COPILOT_PREFETCH_STARTUP_GRACE_MS") else {
            return 2000;
        };
        value.parse().unwrap_or_else(|error| {
            jcode_base::logging::warn(&format!("Invalid Copilot startup grace period: {error}"));
            2000
        })
    }

    fn get_or_create_machine_id() -> String {
        let dir = jcode_base::storage::user_jcode_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from(".jcode"));
        let machine_id_path = dir.join("machine_id");
        if let Ok(id) = std::fs::read_to_string(&machine_id_path) {
            let id = id.trim().to_string();
            if !id.is_empty() {
                return id;
            }
        }
        let id = Uuid::new_v4().to_string().replace('-', "");
        if let Err(error) =
            std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&machine_id_path, &id))
        {
            jcode_base::logging::warn(&format!("Could not persist Copilot machine ID: {error}"));
        }
        id
    }

    pub(super) fn choose_catalog_default(
        &self,
        models: &[copilot_auth::CopilotModelInfo],
    ) -> String {
        let default = copilot_auth::choose_default_model(models);
        let selected = self.selected_model();
        if !self.endpoints.is_enterprise() {
            return default.unwrap_or(selected);
        }
        if models.iter().any(|model| model.id == selected) {
            return selected;
        }
        if let Some(default) = default.filter(|id| models.iter().any(|model| &model.id == id)) {
            return default;
        }
        models
            .iter()
            .find(|model| model.model_picker_enabled)
            .or_else(|| models.first())
            .map(|model| model.id.clone())
            .unwrap_or(selected)
    }

    /// Detect the user's Copilot tier and set the best default model.
    /// Call this after construction. Fetches a bearer token and queries /models.
    /// JCODE_COPILOT_MODEL pins selection, but does not disable discovery.
    pub async fn detect_tier_and_set_default(&self) {
        if let Err(err) = self.refresh_live_catalog().await {
            jcode_base::logging::warn(&format!("Copilot catalog refresh failed: {err:#}"));
        }
        self.mark_init_done();
    }

    pub(super) async fn refresh_live_catalog(&self) -> Result<()> {
        let detect_start = std::time::Instant::now();

        let bearer_start = std::time::Instant::now();
        let bearer = match self.get_bearer_token().await {
            Ok(t) => t,
            Err(e) => {
                jcode_base::logging::info(&format!(
                    "Copilot tier detection: failed to get bearer token after {}ms: {}",
                    bearer_start.elapsed().as_millis(),
                    e
                ));
                return Err(e);
            }
        };

        let fetch_start = std::time::Instant::now();
        match copilot_auth::fetch_available_models_with_endpoints(
            &self.client,
            &bearer,
            &self.endpoints,
        )
        .await
        {
            Ok(models) => {
                // A rejected catalog keeps the last good rows, metadata and cache.
                let mut catalog = ModelCatalog::from_live(&models)?;
                if self.endpoints.is_enterprise() {
                    let preferred = self.choose_catalog_default(&models);
                    if catalog.models.contains(&preferred) {
                        catalog.default = preferred;
                    }
                }
                jcode_base::logging::info(&format!(
                    "Copilot tier detection: bearer={}ms, fetch_models={}ms, total={}ms, {} total, {} selectable, default -> {}. Selectable: [{}]",
                    bearer_start.elapsed().as_millis(),
                    fetch_start.elapsed().as_millis(),
                    detect_start.elapsed().as_millis(),
                    models.len(),
                    catalog.models.len(),
                    catalog.default,
                    catalog.models.join(", "),
                ));
                self.install_model_metadata(
                    models
                        .iter()
                        .map(|model| (model.id.clone(), model.metadata()))
                        .collect(),
                );
                self.persist_catalog(&catalog.models);
                // A pinned selection survives; automatic forks follow the new default.
                *self.catalog.write().unwrap_or_else(|p| p.into_inner()) = catalog;
                self.reconcile_reasoning_effort(&self.selected_model());
            }
            Err(e) => {
                jcode_base::logging::info(&format!(
                    "Copilot tier detection: bearer={}ms, fetch_models={}ms, total={}ms, failed to fetch models: {}",
                    bearer_start.elapsed().as_millis(),
                    fetch_start.elapsed().as_millis(),
                    detect_start.elapsed().as_millis(),
                    e
                ));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn mark_init_done(&self) {
        jcode_base::provider::bump_catalog_generation();
        self.init_done
            .store(true, std::sync::atomic::Ordering::Release);
        self.init_ready.notify_waiters();
        jcode_base::bus::Bus::global().publish_models_updated();
    }

    pub fn complete_init_without_tier_detection(&self) {
        self.mark_init_done();
    }
}
