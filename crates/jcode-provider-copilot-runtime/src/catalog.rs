// Purpose: Load and save model lists with metadata and restore cached effort and routing state.
// Invariants: Partition enterprise snapshots by host, reject empty caches and serialize borrowed data in the existing format.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// └── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
//! Live model discovery and persistent catalog lifecycle.

use super::*;

#[derive(Clone, Default)]
pub(super) enum ModelSelection {
    #[default]
    Automatic,
    /// An onboarding suggestion applies only while the catalog offers it.
    Onboarding(String),
    /// Manual, config and environment selections must never silently change.
    Pinned(String),
}

impl ModelSelection {
    pub(super) fn from_env() -> Self {
        match jcode_env::var("JCODE_COPILOT_MODEL") {
            Ok(id) => {
                let model = jcode_provider_core::strip_own_model_prefix(&id, "copilot:");
                if !model.is_empty() {
                    return Self::Pinned(model.to_owned());
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                jcode_base::logging::warn("Ignoring non-Unicode JCODE_COPILOT_MODEL");
            }
        }
        Self::Automatic
    }

    pub(super) fn resolve(&self, catalog: &ModelCatalog) -> String {
        match self {
            Self::Pinned(id) => id.clone(),
            Self::Onboarding(id) if catalog.models.contains(id) => id.clone(),
            _ => catalog.default.clone(),
        }
    }
}

/// Publish the picker rows, provenance and automatic selection together. An
/// unpinned fork sees a newly discovered catalog without copying a stale ID.
pub(super) struct ModelCatalog {
    pub(super) models: Vec<String>,
    pub(super) default: String,
    pub(super) source: CatalogSource,
}

impl Default for ModelCatalog {
    fn default() -> Self {
        Self {
            models: FALLBACK_MODELS.iter().map(|id| id.to_string()).collect(),
            default: DEFAULT_MODEL.to_owned(),
            source: CatalogSource::None,
        }
    }
}

impl ModelCatalog {
    pub(super) fn onboarding_choice(&self, id: &str) -> ModelSelection {
        if id != self.default && self.models.iter().any(|model| model == id) {
            ModelSelection::Onboarding(id.to_string())
        } else {
            // This includes an older client's retired suggestion or an offline
            // placeholder selected while live discovery was still pending.
            ModelSelection::Automatic
        }
    }

    pub(super) fn from_cache(mut models: Vec<String>) -> Option<Self> {
        models.retain(|id| jcode_base::provider::copilot::is_selectable_model_id(id));
        let ids: Vec<_> = models.iter().map(String::as_str).collect();
        let default = jcode_base::auth::lifecycle::ranked_flagship_for_provider("copilot", &ids)
            .or_else(|| models.first().cloned())?;
        Some(Self {
            models,
            default,
            source: CatalogSource::Cached,
        })
    }

    pub(super) fn from_live(entries: &[copilot_auth::CopilotModelInfo]) -> Result<Self> {
        let selectable: Vec<_> = entries
            .iter()
            .filter(|m| m.is_selectable())
            .cloned()
            .collect();
        // Rank only selectable entries.
        let default = copilot_auth::choose_default_model(&selectable);
        let default = default.filter(|_| !selectable.is_empty()).ok_or_else(|| {
            anyhow::anyhow!(
                "Copilot returned no selectable models. Check access and run `/refresh-model-list`."
            )
        })?;
        Ok(Self {
            models: selectable.into_iter().map(|m| m.id).collect(),
            default,
            source: CatalogSource::Live,
        })
    }
}

#[derive(serde::Serialize)]
struct PersistedCatalogRef<'a> {
    models: &'a [String],
    fetched_at_rfc3339: String,
    model_metadata: &'a HashMap<String, ModelMetadata>,
}

impl CopilotApiProvider {
    pub(super) fn persisted_catalog_filename(&self) -> String {
        if self.endpoints.is_enterprise() {
            format!("copilot_models_cache.{}.json", self.endpoints.host)
        } else {
            "copilot_models_cache.json".to_string()
        }
    }

    pub(super) fn persisted_catalog_path(&self) -> Result<std::path::PathBuf> {
        Ok(jcode_base::storage::app_config_dir()?.join(self.persisted_catalog_filename()))
    }

    pub(super) fn load_persisted_catalog(&self) -> Option<PersistedCatalog> {
        let path = match self.persisted_catalog_path() {
            Ok(path) => path,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Could not resolve Copilot catalog cache: {error:#}"
                ));
                return None;
            }
        };
        if !path.exists() {
            return None;
        }
        match jcode_base::storage::read_json::<PersistedCatalog>(&path) {
            Ok(mut catalog) => {
                // An older client's cache can still list retired picker IDs.
                catalog
                    .models
                    .retain(|id| jcode_base::provider::copilot::is_selectable_model_id(id));
                Some(catalog).filter(|catalog| !catalog.models.is_empty())
            }
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Could not load Copilot catalog cache {}: {error:#}",
                    path.display()
                ));
                None
            }
        }
    }

    pub(super) fn persist_catalog(&self, models: &[String]) {
        if models.is_empty() {
            return;
        }
        let path = match self.persisted_catalog_path() {
            Ok(path) => path,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Could not resolve Copilot catalog cache: {error:#}"
                ));
                return;
            }
        };
        let metadata = self
            .model_metadata
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let payload = PersistedCatalogRef {
            models,
            fetched_at_rfc3339: Utc::now().to_rfc3339(),
            model_metadata: &metadata,
        };
        if let Err(error) = jcode_base::storage::write_json(&path, &payload) {
            jcode_base::logging::warn(&format!(
                "Failed to persist Copilot model catalog {}: {}",
                path.display(),
                error
            ));
        }
    }

    pub(super) fn seed_cached_catalog(&self) {
        if let Some(catalog) = self.load_persisted_catalog() {
            self.restore_cached_catalog(catalog);
        } else {
            self.install_model_metadata(HashMap::new());
        }
    }

    pub(super) fn restore_cached_catalog(&self, catalog: PersistedCatalog) {
        self.install_model_metadata(catalog.model_metadata);
        if let Some(cached) = ModelCatalog::from_cache(catalog.models) {
            *self.catalog.write().unwrap_or_else(|p| p.into_inner()) = cached;
        }
        self.reconcile_reasoning_effort(&self.selected_model());
    }

    pub(super) fn model_catalog_detail_impl(&self) -> String {
        match self
            .catalog
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .source
        {
            CatalogSource::Live => String::new(),
            CatalogSource::Cached => "cached live catalog".to_string(),
            CatalogSource::None => "catalog still loading".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_catalog_ref_matches_legacy_json_and_borrows_models() {
        for models in [
            vec![],
            vec!["copilot-future-2099".to_owned()],
            vec!["未来/🦀".to_owned(), "quoted\"\\\n\tmodel".to_owned()],
        ] {
            let timestamp = "2026-11-16T06:27:30.477+00:00".to_owned();
            let metadata = HashMap::from([(
                "copilot-future-2099".to_owned(),
                ModelMetadata {
                    max_output_tokens: Some(65536),
                    supported_endpoints: vec!["/responses".to_owned()],
                    ..Default::default()
                },
            )]);
            let payload = PersistedCatalogRef {
                models: &models,
                fetched_at_rfc3339: timestamp.clone(),
                model_metadata: &metadata,
            };
            let legacy = PersistedCatalog {
                models: models.clone(),
                fetched_at_rfc3339: timestamp,
                model_metadata: metadata.clone(),
            };
            assert!(std::ptr::eq(payload.models, models.as_slice()));
            assert!(std::ptr::eq(payload.model_metadata, &metadata));
            for (borrowed, original) in payload.models.iter().zip(&models) {
                assert_eq!(borrowed.as_ptr(), original.as_ptr());
            }
            assert_eq!(
                serde_json::to_vec(&payload).unwrap(),
                serde_json::to_vec(&legacy).unwrap()
            );
            assert_eq!(
                serde_json::to_vec_pretty(&payload).unwrap(),
                serde_json::to_vec_pretty(&legacy).unwrap()
            );
        }
    }
}
