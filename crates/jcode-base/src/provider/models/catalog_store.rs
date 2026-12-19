// Purpose: Define the scoped native model snapshot schema and read stored catalogs.
// Invariants: Missing or unreadable snapshots yield no catalog. Absent context, effort and service-tier maps default to empty.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/catalog_store.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models/catalog_store.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/hydration_tests.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// └── crates/jcode-base/src/provider/models/ownership_tests.rs

//! Purpose: own native catalog snapshot schema and storage reads for scoped metadata.
//! Invariants: one schema validates every reader and missing or malformed storage yields no catalog.
//! Inbound: model_catalog_state.rs persistence and catalog_metadata.rs scoped context lookup.
//! Outbound: crate::storage JSON reads and app configuration directory resolution.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct PersistedModelCatalogStore {
    pub(super) scopes: HashMap<String, PersistedModelCatalogScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedModelCatalogScope {
    pub(super) models: Vec<String>,
    #[serde(default)]
    pub(super) context_limits: HashMap<String, usize>,
    #[serde(default)]
    pub(super) reasoning_efforts: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub(super) service_tiers: HashMap<String, Vec<String>>,
    pub(super) observed_at_unix_secs: u64,
}

pub(super) fn model_catalog_cache_path(file_name: &str) -> anyhow::Result<PathBuf> {
    Ok(crate::storage::app_config_dir()?.join(file_name))
}

pub(super) fn load_persisted_model_catalog_store(
    file_name: &str,
) -> Option<PersistedModelCatalogStore> {
    let path = match model_catalog_cache_path(file_name) {
        Ok(path) => path,
        Err(error) => {
            crate::logging::warn(&format!("Could not locate model catalog: {error:#}"));
            return None;
        }
    };
    match crate::storage::read_json(&path) {
        Ok(store) => Some(store),
        Err(error) => {
            if path.exists() {
                crate::logging::warn(&format!(
                    "Could not read model catalog {}: {error:#}",
                    path.display()
                ));
            }
            None
        }
    }
}
