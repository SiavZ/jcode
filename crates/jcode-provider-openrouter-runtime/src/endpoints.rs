// Purpose: Read cached per-model endpoints and perform ordinary or forced endpoint fetches.
// Invariants: Only routing-enabled catalog clients fetch endpoints and a forced read bypasses the cached list.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// └── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
use super::*;

impl OpenRouterProvider {
    pub(super) fn cached_endpoints(&self, model: &str) -> Option<Vec<EndpointInfo>> {
        load_endpoints_disk_cache(model).or_else(|| {
            let Ok(cache) = self.endpoints_cache.try_read() else {
                return None;
            };
            cache.get(model).map(|(_, eps)| eps.clone())
        })
    }

    /// Fetch per-provider endpoint data for a model from OpenRouter API.
    /// Returns cached data if available and fresh (1-hour TTL).
    pub async fn fetch_endpoints(&self, model: &str) -> Result<Vec<EndpointInfo>> {
        if !self.supports_provider_features || !self.supports_model_catalog {
            return Ok(Vec::new());
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // Check in-memory cache
        {
            let cache = self.endpoints_cache.read().await;
            if let Some((cached_at, endpoints)) = cache.get(model)
                && now - cached_at < ENDPOINTS_CACHE_TTL_SECS
            {
                return Ok(endpoints.clone());
            }
        }

        // Check disk cache
        if let Some(endpoints) = load_endpoints_disk_cache(model) {
            let mut cache = self.endpoints_cache.write().await;
            cache.insert(model.to_string(), (now, endpoints.clone()));
            return Ok(endpoints);
        }

        // Fetch from API
        let url = format!("{}/models/{}/endpoints", self.api_base, model);
        let response = (self.auth)()?
            .apply(self.client.get(&url))
            .await?
            .send()
            .await
            .context("Failed to fetch endpoint data")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = jcode_base::util::http_error_body(response, "HTTP error").await;
            anyhow::bail!("Endpoints API error ({}): {}", status, body);
        }

        #[derive(Deserialize)]
        struct EndpointsWrapper {
            endpoints: Vec<EndpointInfo>,
        }

        #[derive(Deserialize)]
        struct EndpointsResponse {
            data: EndpointsWrapper,
        }

        let resp: EndpointsResponse = response
            .json()
            .await
            .context("Failed to parse endpoints response")?;

        let endpoints = resp.data.endpoints;

        // Save to disk cache
        save_endpoints_disk_cache(model, &endpoints);

        // Update in-memory cache
        {
            let mut cache = self.endpoints_cache.write().await;
            cache.insert(model.to_string(), (now, endpoints.clone()));
        }

        Ok(endpoints)
    }

    /// Force refresh per-provider endpoint data for a model from the API.
    pub async fn refresh_endpoints(&self, model: &str) -> Result<Vec<EndpointInfo>> {
        if !self.supports_provider_features || !self.supports_model_catalog {
            return Ok(Vec::new());
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let url = format!("{}/models/{}/endpoints", self.api_base, model);
        let response = (self.auth)()?
            .apply(self.client.get(&url))
            .await?
            .send()
            .await
            .context("Failed to refresh endpoint data")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = jcode_base::util::http_error_body(response, "HTTP error").await;
            anyhow::bail!("Endpoints API error ({}): {}", status, body);
        }

        #[derive(Deserialize)]
        struct EndpointsWrapper {
            endpoints: Vec<EndpointInfo>,
        }

        #[derive(Deserialize)]
        struct EndpointsResponse {
            data: EndpointsWrapper,
        }

        let resp: EndpointsResponse = response
            .json()
            .await
            .context("Failed to parse endpoints response")?;

        let endpoints = resp.data.endpoints;
        save_endpoints_disk_cache(model, &endpoints);

        let mut cache = self.endpoints_cache.write().await;
        cache.insert(model.to_string(), (now, endpoints.clone()));

        Ok(endpoints)
    }
}
