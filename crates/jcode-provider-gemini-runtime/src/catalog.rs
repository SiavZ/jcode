// Purpose: Fetch Code Assist or paginated Developer API catalogs and persist discovered IDs by endpoint and route.
// Invariants: Capture the endpoint before awaiting, bypass the 15-minute cache on forced refresh and publish only complete nonempty results to the cache.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/onboarding.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// └── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
//! Live model discovery and persistent catalog lifecycle.

use super::*;

#[derive(serde::Serialize)]
struct PersistedCatalogRef<'a> {
    models: &'a [String],
    fetched_at_rfc3339: String,
}

impl GeminiAuthMode {
    // Capture the exact request endpoint before any await. Never put credentials in the cache key.
    pub(super) fn catalog_endpoint(&self) -> (u64, String) {
        let (mode, url) = match self {
            Self::ApiKey(_) => ("developer", GeminiProvider::developer_api_base_url()),
            Self::Oauth => ("code-assist", GeminiProvider::base_url()),
        };
        (jcode_provider_core::stable_hash_json(&(mode, &url)), url)
    }
}

impl GeminiProvider {
    pub(super) fn persisted_catalog_path(scope: u64) -> Result<std::path::PathBuf> {
        Ok(jcode_base::storage::app_config_dir()?
            .join(format!("gemini_models_cache_{scope:016x}.json")))
    }

    fn load_persisted_catalog(scope: u64) -> Result<PersistedCatalog> {
        let path = Self::persisted_catalog_path(scope)?;
        let catalog: PersistedCatalog = jcode_base::storage::read_json(&path)?;
        anyhow::ensure!(!catalog.models.is_empty(), "empty Gemini model catalog");
        Ok(catalog)
    }

    pub(super) fn cached_catalog(&self, scope: u64) -> PersistedCatalog {
        self.fetched_models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(scope)
            .or_insert_with(|| {
                Self::load_persisted_catalog(scope).unwrap_or_else(|error| {
                    jcode_base::logging::debug(&format!(
                        "Gemini model catalog {scope:016x} unavailable: {error}"
                    ));
                    PersistedCatalog::default()
                })
            })
            .clone()
    }

    pub(super) async fn refresh_available_models(&self, force: bool) -> Result<()> {
        let mode = Self::auth_mode();
        let (scope, base_url) = mode.catalog_endpoint();
        if !force
            && let Ok(timestamp) =
                chrono::DateTime::parse_from_rfc3339(&self.cached_catalog(scope).fetched_at_rfc3339)
            && (0..15 * 60).contains(&(Utc::now().timestamp() - timestamp.timestamp()))
        {
            return Ok(());
        }
        let models = match mode {
            GeminiAuthMode::ApiKey(api_key) => {
                self.fetch_developer_models(&base_url, &api_key).await?
            }
            GeminiAuthMode::Oauth => self.fetch_code_assist_models(&base_url).await?,
        };
        if models.is_empty() {
            return Ok(());
        }
        jcode_base::logging::info(&format!("Discovered Gemini models: {}", models.join(", ")));
        let payload = PersistedCatalogRef {
            models: &models,
            fetched_at_rfc3339: Utc::now().to_rfc3339(),
        };
        if let Err(error) = Self::persisted_catalog_path(scope)
            .and_then(|path| jcode_base::storage::write_json(&path, &payload))
        {
            jcode_base::logging::warn(&format!(
                "Failed to persist Gemini model catalog {scope:016x}: {error}"
            ));
        }
        self.fetched_models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                scope,
                PersistedCatalog {
                    fetched_at_rfc3339: payload.fetched_at_rfc3339,
                    models,
                },
            );
        Ok(())
    }

    async fn fetch_code_assist_models(&self, base_url: &str) -> Result<Vec<String>> {
        let project_id_env = gemini_auth::cloud_project();
        let load_req = load_code_assist_request(
            project_id_env.clone(),
            client_metadata(project_id_env.clone()),
        );
        let response: Value = match self.post_json(base_url, "loadCodeAssist", &load_req).await {
            Ok(response) => response,
            Err(err) if is_vpc_sc_error(&err) => Value::Null,
            Err(err) => {
                return Err(err).context("Gemini model discovery failed during loadCodeAssist");
            }
        };

        Ok(extract_gemini_model_ids(&response))
    }

    /// Discover models via the official Developer API `ListModels` endpoint.
    /// Returned names look like `models/gemini-2.5-pro`, so strip the prefix
    /// before normalizing through the shared catalog merge.
    async fn fetch_developer_models(&self, base_url: &str, api_key: &str) -> Result<Vec<String>> {
        let catalog_url = format!("{base_url}/models");
        let mut url = reqwest::Url::parse(&catalog_url)?;
        let mut raw = Vec::new();
        let mut seen_tokens = std::collections::HashSet::new();
        loop {
            let response: Value = self
                .get_json_api_key(url.as_str(), api_key, "ListModels")
                .await
                .context("Gemini Developer API model discovery failed")?;
            let page = response
                .get("models")
                .and_then(Value::as_array)
                .context("Gemini ListModels response missing models array")?;
            raw.extend(page.iter().filter_map(|model| {
                // Exclude embedding-only models even if their names look like
                // chat models. Missing metadata remains compatible with proxies.
                if model
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_some_and(|methods| {
                        !methods.iter().any(|method| method == "generateContent")
                    })
                {
                    return None;
                }
                model
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|name| name.trim_start_matches("models/").to_string())
            }));
            let Some(token) = response.get("nextPageToken") else {
                break;
            };
            let token = token
                .as_str()
                .context("Gemini ListModels nextPageToken must be a string")?;
            if token.is_empty() {
                break;
            }
            anyhow::ensure!(
                seen_tokens.insert(token.to_string()) && seen_tokens.len() <= 100,
                "Gemini ListModels pagination repeated a token or exceeded 100 pages"
            );
            // Tokens are opaque and must be URL-encoded, not interpolated.
            url.set_query(None);
            url.query_pairs_mut().append_pair("pageToken", token);
        }

        Ok(merge_gemini_model_lists(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_catalog_ref_matches_legacy_json_and_borrows_models() {
        for models in [
            vec![],
            vec!["gemini-future-2099".to_owned()],
            vec!["未来/🦀".to_owned(), "quoted\"\\\n\tmodel".to_owned()],
        ] {
            let timestamp = "2026-11-16T06:27:30.477+00:00".to_owned();
            let payload = PersistedCatalogRef {
                models: &models,
                fetched_at_rfc3339: timestamp.clone(),
            };
            let legacy = PersistedCatalog {
                models: models.clone(),
                fetched_at_rfc3339: timestamp,
            };
            assert!(std::ptr::eq(payload.models, models.as_slice()));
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
