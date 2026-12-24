// Purpose: Save the last discovered Cursor model list and seed a new provider from it.
// Invariants: Never save or restore an empty list, and keep the caller model strings in place while writing.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/catalog_cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use super::CursorCliProvider;
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct PersistedCatalog {
    pub(super) models: Vec<String>,
    pub(super) fetched_at_rfc3339: String,
}

/// Write-only view that keeps the caller's model strings in place.
#[derive(Serialize)]
struct PersistedCatalogRef<'a> {
    models: &'a [String],
    fetched_at_rfc3339: String,
}

impl CursorCliProvider {
    pub(super) fn persisted_catalog_path() -> Result<std::path::PathBuf> {
        Ok(jcode_base::storage::app_config_dir()?.join("cursor_models_cache.json"))
    }

    fn load_persisted_catalog() -> Option<PersistedCatalog> {
        let path = Self::persisted_catalog_path().ok()?;
        jcode_base::storage::read_json(&path)
            .ok()
            .filter(|catalog: &PersistedCatalog| !catalog.models.is_empty())
    }

    pub(super) fn persist_catalog(models: &[String]) {
        if models.is_empty() {
            return;
        }
        let Ok(path) = Self::persisted_catalog_path() else {
            return;
        };
        let payload = PersistedCatalogRef {
            models,
            fetched_at_rfc3339: Utc::now().to_rfc3339(),
        };
        if let Err(error) = jcode_base::storage::write_json(&path, &payload) {
            jcode_base::logging::warn(&format!(
                "Failed to persist Cursor model catalog {}: {}",
                path.display(),
                error
            ));
        }
    }

    pub(super) fn seed_cached_catalog(&self) {
        if let Some(catalog) = Self::load_persisted_catalog()
            && let Ok(mut models) = self.fetched_models.write()
        {
            *models = catalog.models;
        }
    }
}

#[cfg(test)]
mod catalog_persistence_tests {
    use super::*;

    #[test]
    fn borrowed_catalog_matches_owned_json_without_copying_models() {
        for models in [
            Vec::<String>::new(),
            vec![
                "future-cursor-model-2099".to_string(),
                "模型-🦀".to_string(),
                "escaped-\"model\"\\path\n\t".to_string(),
            ],
        ] {
            let timestamp = "2026-11-16T06:29:12.910+00:00";
            let legacy = PersistedCatalog {
                models: models.clone(),
                fetched_at_rfc3339: timestamp.to_string(),
            };
            let borrowed = PersistedCatalogRef {
                models: &models,
                fetched_at_rfc3339: timestamp.to_string(),
            };
            assert_eq!(borrowed.models.as_ptr(), models.as_ptr());
            for (view, source) in borrowed.models.iter().zip(&models) {
                assert!(std::ptr::eq(view, source));
                assert_eq!(view.as_ptr(), source.as_ptr());
            }
            assert_eq!(
                serde_json::to_vec(&borrowed).unwrap(),
                serde_json::to_vec(&legacy).unwrap()
            );
            assert_eq!(
                serde_json::to_vec_pretty(&borrowed).unwrap(),
                serde_json::to_vec_pretty(&legacy).unwrap()
            );
            let round_trip: PersistedCatalog =
                serde_json::from_slice(&serde_json::to_vec(&borrowed).unwrap()).unwrap();
            assert_eq!(round_trip.models, models);
            assert_eq!(round_trip.fetched_at_rfc3339, timestamp);
        }
    }
}
