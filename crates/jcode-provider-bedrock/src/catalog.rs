// Purpose: Initialize provider state, discover foundation models and inference profiles and persist regional snapshots.
// Invariants: Reject mismatched cached regions and never replace a complete catalog with a failed later page.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: anyhow [runtime]
// ├── external: aws-sdk-bedrock [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// └── crates/jcode-provider-bedrock/src/tests/routes.rs
//! Live model discovery and persistent catalog lifecycle.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedCatalog {
    models: Vec<String>,
    inference_profiles: Vec<String>,
    #[serde(default)]
    profile_required_models: Vec<String>,
    #[serde(default)]
    inference_profile_routes: HashMap<String, String>,
    #[serde(default)]
    legacy_models: Vec<String>,
    region: Option<String>,
    fetched_at_rfc3339: String,
}

#[derive(Serialize)]
struct BorrowedCatalog<'a> {
    models: &'a [String],
    inference_profiles: &'a [String],
    #[serde(serialize_with = "serialize_model_set")]
    profile_required_models: &'a HashSet<String>,
    inference_profile_routes: &'a HashMap<String, String>,
    #[serde(serialize_with = "serialize_model_set")]
    legacy_models: &'a HashSet<String>,
    region: Option<String>,
    fetched_at_rfc3339: String,
}

fn serialize_model_set<S: serde::Serializer>(
    models: &HashSet<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    // Match the legacy iter().cloned().collect::<Vec<_>>() sequence without
    // allocating a temporary vector or cloning its strings.
    serializer.collect_seq(models.iter())
}

impl BedrockProvider {
    pub fn new() -> Self {
        let model =
            jcode_env::var("JCODE_BEDROCK_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
        let provider = Self {
            usage_recorder: None,
            model: Arc::new(RwLock::new(model)),
            effort: Arc::new(RwLock::new(Self::env_or_config("JCODE_BEDROCK_EFFORT"))),
            fetched_models: Arc::new(RwLock::new(Vec::new())),
            fetched_inference_profiles: Arc::new(RwLock::new(Vec::new())),
            profile_required_models: Arc::new(RwLock::new(HashSet::new())),
            inference_profile_routes: Arc::new(RwLock::new(HashMap::new())),
            legacy_models: Arc::new(RwLock::new(HashSet::new())),
        };
        provider.seed_cached_catalog();
        provider
    }

    #[cfg(feature = "aws-sdk")]
    pub(super) async fn refresh_catalog(&self) -> Result<(Vec<String>, Vec<String>)> {
        let client = Self::control_client().await;
        self.refresh_catalog_with_client(&client).await
    }

    #[cfg(feature = "aws-sdk")]
    pub(super) async fn refresh_catalog_with_client(
        &self,
        client: &BedrockControlClient,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let mut models = Vec::new();
        let mut profile_required_models = HashSet::new();
        let mut legacy_models = HashSet::new();
        let model_resp = client
            .list_foundation_models()
            .send()
            .await
            .map_err(|err| {
                anyhow::anyhow!(Self::classify_error_message(&Self::sdk_error_message(&err)))
            })?;
        for summary in model_resp.model_summaries() {
            let model_id = summary.model_id();
            if !model_id.is_empty() {
                models.push(model_id.to_string());
                let inference_types = summary.inference_types_supported();
                let supports_on_demand = inference_types
                    .iter()
                    .any(|kind| kind.as_str() == "ON_DEMAND");
                let supports_inference_profile = inference_types
                    .iter()
                    .any(|kind| kind.as_str() == "INFERENCE_PROFILE");
                if supports_inference_profile && !supports_on_demand {
                    profile_required_models.insert(model_id.to_string());
                }
                if summary
                    .model_lifecycle()
                    .map(|lifecycle| lifecycle.status().as_str() == "LEGACY")
                    .unwrap_or(false)
                {
                    legacy_models.insert(model_id.to_string());
                }
            }
        }
        models.sort();
        models.dedup();

        let mut profiles = Vec::new();
        let mut inference_profile_routes = HashMap::new();
        let mut profile_pages = client.list_inference_profiles().into_paginator().send();
        let mut received_profile_page = false;
        while let Some(page) = profile_pages.next().await {
            let resp = match page {
                Ok(resp) => resp,
                Err(err) => {
                    // Never replace a complete warm profile catalog with the
                    // prefix of a paginated response after a later-page error.
                    if received_profile_page {
                        return Err(anyhow::anyhow!(Self::classify_error_message(
                            &Self::sdk_error_message(&err)
                        )));
                    }
                    jcode_logging::info(&format!(
                        "Bedrock inference profile discovery skipped: {}",
                        Self::classify_error_message(&Self::sdk_error_message(&err))
                    ));
                    break;
                }
            };
            received_profile_page = true;
            for summary in resp.inference_profile_summaries() {
                let id = summary.inference_profile_id();
                if !id.is_empty() {
                    profiles.push(id.to_string());
                }
                let arn = summary.inference_profile_arn();
                if !arn.is_empty() {
                    profiles.push(arn.to_string());
                }
                if summary.status().as_str() == "ACTIVE" && !id.is_empty() {
                    for model in summary.models() {
                        if let Some(model_arn) = model.model_arn()
                            && let Some(foundation_model) =
                                Self::foundation_model_id_from_arn(model_arn)
                        {
                            Self::insert_preferred_profile_route(
                                &mut inference_profile_routes,
                                &foundation_model,
                                id,
                            );
                        }
                    }
                }
            }
        }
        profiles.sort();
        profiles.dedup();
        Self::merge_profile_routes_from_profile_ids(&mut inference_profile_routes, profiles.iter());

        if let Ok(mut guard) = self.fetched_models.write() {
            *guard = models.clone();
        }
        if let Ok(mut guard) = self.fetched_inference_profiles.write() {
            *guard = profiles.clone();
        }
        if let Ok(mut guard) = self.profile_required_models.write() {
            *guard = profile_required_models.clone();
        }
        if let Ok(mut guard) = self.inference_profile_routes.write() {
            *guard = inference_profile_routes.clone();
        }
        if let Ok(mut guard) = self.legacy_models.write() {
            *guard = legacy_models.clone();
        }
        Self::persist_catalog(
            &models,
            &profiles,
            &profile_required_models,
            &inference_profile_routes,
            &legacy_models,
        );
        Ok((models, profiles))
    }

    pub(super) fn persisted_catalog_path() -> Result<std::path::PathBuf> {
        Ok(jcode_storage::app_config_dir()?.join("bedrock_models_cache.json"))
    }

    fn load_persisted_catalog() -> Option<PersistedCatalog> {
        // The persisted catalog is an optional warm-start hint. Missing or
        // unreadable configuration/cache data must leave live discovery usable.
        let path = match Self::persisted_catalog_path() {
            Ok(path) => path,
            Err(error) => {
                jcode_logging::debug(&format!("Model catalog cache path unavailable: {error}"));
                return None;
            }
        };
        match jcode_storage::read_json(&path) {
            Ok(catalog) => Some(catalog),
            Err(error) => {
                jcode_logging::debug(&format!(
                    "Model catalog cache {} unavailable: {error}",
                    path.display()
                ));
                None
            }
        }
    }

    // Only written from aws-sdk catalog refreshes, but kept ungated so cached
    // catalogs behave identically in both build modes (and for tests).
    #[cfg_attr(not(feature = "aws-sdk"), allow(dead_code))]
    pub(super) fn persist_catalog(
        models: &[String],
        inference_profiles: &[String],
        profile_required_models: &HashSet<String>,
        inference_profile_routes: &HashMap<String, String>,
        legacy_models: &HashSet<String>,
    ) {
        let Ok(path) = Self::persisted_catalog_path() else {
            return;
        };
        let payload = BorrowedCatalog {
            models,
            inference_profiles,
            profile_required_models,
            inference_profile_routes,
            legacy_models,
            region: Self::configured_region(),
            fetched_at_rfc3339: chrono::Utc::now().to_rfc3339(),
        };
        if let Err(err) = jcode_storage::write_json(&path, &payload) {
            jcode_logging::warn(&format!(
                "Failed to persist Bedrock model catalog {}: {}",
                path.display(),
                err
            ));
        }
    }

    pub(super) fn seed_cached_catalog(&self) {
        if let Some(catalog) = Self::load_persisted_catalog() {
            let configured_region = Self::configured_region();
            if catalog.region.as_deref() != configured_region.as_deref() {
                jcode_logging::info(&format!(
                    "Ignoring Bedrock model cache for region {:?}; configured region is {:?}",
                    catalog.region, configured_region
                ));
                return;
            }
            let PersistedCatalog {
                models: cached_models,
                inference_profiles,
                profile_required_models,
                inference_profile_routes,
                legacy_models,
                ..
            } = catalog;
            let mut inference_profile_routes = inference_profile_routes;
            Self::merge_profile_routes_from_profile_ids(
                &mut inference_profile_routes,
                inference_profiles.iter(),
            );
            if let Ok(mut guard) = self.fetched_models.write() {
                *guard = cached_models;
            }
            if let Ok(mut profiles) = self.fetched_inference_profiles.write() {
                *profiles = inference_profiles;
            }
            if let Ok(mut required) = self.profile_required_models.write() {
                *required = profile_required_models.into_iter().collect();
            }
            if let Ok(mut routes) = self.inference_profile_routes.write() {
                *routes = inference_profile_routes;
            }
            if let Ok(mut legacy) = self.legacy_models.write() {
                *legacy = legacy_models.into_iter().collect();
            }
        }
    }
}

impl Default for BedrockProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_catalog_preserves_exact_legacy_json() {
        // Exercise independently empty/populated collections, including a future
        // model that is not part of any built-in model list. No AWS calls needed.
        for mask in 0..32 {
            let models = if mask & 1 != 0 {
                vec![
                    "future.vendor.model-2099-v42:0".to_owned(),
                    "model-b".to_owned(),
                ]
            } else {
                vec![]
            };
            let profiles = if mask & 2 != 0 {
                vec!["us.future.vendor.model-2099-v42:0".to_owned()]
            } else {
                vec![]
            };
            let required = if mask & 4 != 0 {
                HashSet::from(["required-a".to_owned(), "required-b".to_owned()])
            } else {
                HashSet::new()
            };
            let routes = if mask & 8 != 0 {
                HashMap::from([
                    ("model-a".to_owned(), "profile-a".to_owned()),
                    ("model-b".to_owned(), "profile-b".to_owned()),
                ])
            } else {
                HashMap::new()
            };
            let legacy_models = if mask & 16 != 0 {
                HashSet::from(["legacy-a".to_owned(), "legacy-b".to_owned()])
            } else {
                HashSet::new()
            };
            for region in [None, Some("us-west-2".to_owned())] {
                let timestamp = "2026-11-16T06:29:12+00:00".to_owned();
                let legacy = PersistedCatalog {
                    models: models.clone(),
                    inference_profiles: profiles.clone(),
                    profile_required_models: required.iter().cloned().collect(),
                    inference_profile_routes: routes.clone(),
                    legacy_models: legacy_models.iter().cloned().collect(),
                    region: region.clone(),
                    fetched_at_rfc3339: timestamp.clone(),
                };
                let borrowed = BorrowedCatalog {
                    models: &models,
                    inference_profiles: &profiles,
                    profile_required_models: &required,
                    inference_profile_routes: &routes,
                    legacy_models: &legacy_models,
                    region,
                    fetched_at_rfc3339: timestamp,
                };
                assert_eq!(
                    serde_json::to_string(&borrowed).unwrap(),
                    serde_json::to_string(&legacy).unwrap(),
                    "compact JSON mismatch for mask {mask}"
                );
                let pretty = serde_json::to_string_pretty(&borrowed).unwrap();
                assert_eq!(
                    pretty,
                    serde_json::to_string_pretty(&legacy).unwrap(),
                    "pretty JSON mismatch for mask {mask}"
                );
                let decoded: PersistedCatalog = serde_json::from_str(&pretty).unwrap();
                assert_eq!(decoded.models, models);
                assert_eq!(decoded.inference_profiles, profiles);
                assert_eq!(decoded.inference_profile_routes, routes);
            }
        }
    }
}
