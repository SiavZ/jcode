// Purpose: Send authenticated Code Assist and Developer API JSON, operation and streaming requests.
// Invariants: Rebuild the client once on transient send failure, reuse serialized bytes and carry retry hints through terminal errors.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// └── crates/jcode-provider-gemini-runtime/src/state.rs
use super::*;

impl GeminiProvider {
    /// Send a request with a single transient-error retry, transparently
    /// rebuilding the HTTP client on the second attempt. The `make` closure
    /// produces a fully-configured (auth + body) request builder for each try.
    async fn send_with_retry<F>(&self, make: F, url: &str) -> Result<reqwest::Response>
    where
        F: Fn(reqwest::Client) -> reqwest::RequestBuilder,
    {
        let mut last_error: Option<anyhow::Error> = None;
        for attempt in 0..2 {
            let client = if attempt == 0 {
                self.client.clone()
            } else {
                gemini_http_client()
            };
            match make(client).send().await {
                Ok(response) => return Ok(response),
                Err(err) if attempt == 0 && is_transient_gemini_transport_error(&err) => {
                    last_error = Some(err.into());
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                Err(err) => {
                    return Err(err).with_context(|| format!("Gemini request to {} failed", url));
                }
            }
        }
        let err = last_error.unwrap_or_else(|| anyhow::anyhow!("Gemini request failed"));
        Err(err).with_context(|| format!("Gemini request to {} failed", url))
    }

    pub(super) async fn post_json<T: DeserializeOwned>(
        &self,
        base_url: &str,
        method: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let tokens = gemini_auth::load_or_refresh_tokens().await?;
        let url = format!("{base_url}:{method}");
        let body_bytes = replayable_json_body(body)?;
        // Code Assist enforces a short-window burst limiter that returns 429
        // RESOURCE_EXHAUSTED with "quota will reset after 0s" even when the
        // daily bucket has plenty left. Those clear within seconds, so retry
        // them with backoff instead of failing the turn. The same applies to
        // transient 5xx from Google's side ("Authentication backend
        // unavailable", "No capacity available"), which otherwise kill a
        // long session mid-turn.
        let mut attempt: u32 = 0;
        loop {
            let resp = self
                .send_with_retry(
                    |client| {
                        client
                            .post(&url)
                            .bearer_auth(&tokens.access_token)
                            .header(reqwest::header::CONTENT_TYPE, "application/json")
                            .body(body_bytes.clone())
                    },
                    &url,
                )
                .await?;

            if !resp.status().is_success() {
                let status = resp.status();
                let retry_after = jcode_provider_core::retry_after::retry_after(resp.headers());
                let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
                if let Some(delay) = gemini_http_retry_delay(
                    method,
                    status,
                    &body,
                    attempt,
                    retry_after.map(|hint| hint.remaining()),
                ) {
                    jcode_base::logging::warn(&format!(
                        "Gemini {} hit transient HTTP {} (attempt {}/{}); retrying in {:?}",
                        method,
                        status.as_u16(),
                        attempt + 1,
                        MAX_HTTP_RETRIES,
                        delay
                    ));
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "Gemini request {} failed (HTTP {}): {}",
                        method,
                        status,
                        body.trim()
                    ),
                    retry_after,
                ));
            }

            return resp
                .json()
                .await
                .with_context(|| format!("Failed to parse Gemini {} response", method));
        }
    }

    /// POST a JSON body to a Code Assist SSE streaming endpoint (`?alt=sse`)
    /// with the same transient 429/5xx retry policy as `post_json`, returning
    /// the raw streaming `reqwest::Response` once HTTP 200 OK is established.
    pub(super) async fn post_sse(
        &self,
        method: &str,
        body: &impl Serialize,
    ) -> Result<reqwest::Response> {
        let tokens = gemini_auth::load_or_refresh_tokens().await?;
        let url = format!("{}:{method}?alt=sse", Self::base_url());
        let body_bytes = replayable_json_body(body)?;
        let mut attempt: u32 = 0;
        loop {
            let resp = self
                .send_with_retry(
                    |client| {
                        client
                            .post(&url)
                            .bearer_auth(&tokens.access_token)
                            .header(reqwest::header::CONTENT_TYPE, "application/json")
                            .header(reqwest::header::ACCEPT, "text/event-stream")
                            .body(body_bytes.clone())
                    },
                    &url,
                )
                .await?;

            if !resp.status().is_success() {
                let status = resp.status();
                let retry_after = jcode_provider_core::retry_after::retry_after(resp.headers());
                let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
                if let Some(delay) = gemini_http_retry_delay(
                    method,
                    status,
                    &body,
                    attempt,
                    retry_after.map(|hint| hint.remaining()),
                ) {
                    jcode_base::logging::warn(&format!(
                        "Gemini {} hit transient HTTP {} (attempt {}/{}); retrying in {:?}",
                        method,
                        status.as_u16(),
                        attempt + 1,
                        MAX_HTTP_RETRIES,
                        delay
                    ));
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "Gemini request {} failed (HTTP {}): {}",
                        method,
                        status,
                        body.trim()
                    ),
                    retry_after,
                ));
            }

            return Ok(resp);
        }
    }

    /// POST a JSON body to an official Gemini Developer API SSE streaming
    /// endpoint (`?alt=sse`), authenticating with `x-goog-api-key`.
    pub(super) async fn post_sse_api_key(
        &self,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        label: &str,
    ) -> Result<reqwest::Response> {
        let body_bytes = replayable_json_body(body)?;
        let mut attempt: u32 = 0;
        loop {
            let resp = self
                .send_with_retry(
                    |client| {
                        client
                            .post(url)
                            .header("x-goog-api-key", api_key)
                            .header(reqwest::header::CONTENT_TYPE, "application/json")
                            .header(reqwest::header::ACCEPT, "text/event-stream")
                            .body(body_bytes.clone())
                    },
                    url,
                )
                .await?;

            if !resp.status().is_success() {
                let status = resp.status();
                let retry_after = jcode_provider_core::retry_after::retry_after(resp.headers());
                let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
                if let Some(delay) = gemini_http_retry_delay(
                    label,
                    status,
                    &body,
                    attempt,
                    retry_after.map(|hint| hint.remaining()),
                ) {
                    jcode_base::logging::warn(&format!(
                        "Gemini {} hit transient HTTP {} (attempt {}/{}); retrying in {:?}",
                        label,
                        status.as_u16(),
                        attempt + 1,
                        MAX_HTTP_RETRIES,
                        delay
                    ));
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "Gemini request {} failed (HTTP {}): {}",
                        label,
                        status,
                        body.trim()
                    ),
                    retry_after,
                ));
            }

            return Ok(resp);
        }
    }

    /// POST a JSON body to the official Gemini Developer API, authenticating
    /// with an `x-goog-api-key` header instead of an OAuth bearer token.
    pub(super) async fn post_json_api_key<T: DeserializeOwned>(
        &self,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        label: &str,
    ) -> Result<T> {
        let body_bytes = replayable_json_body(body)?;
        let mut attempt: u32 = 0;
        loop {
            let resp = self
                .send_with_retry(
                    |client| {
                        client
                            .post(url)
                            .header("x-goog-api-key", api_key)
                            .header(reqwest::header::CONTENT_TYPE, "application/json")
                            .body(body_bytes.clone())
                    },
                    url,
                )
                .await?;

            if !resp.status().is_success() {
                let status = resp.status();
                let retry_after = jcode_provider_core::retry_after::retry_after(resp.headers());
                let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
                if let Some(delay) = gemini_http_retry_delay(
                    label,
                    status,
                    &body,
                    attempt,
                    retry_after.map(|hint| hint.remaining()),
                ) {
                    jcode_base::logging::warn(&format!(
                        "Gemini {} hit transient HTTP {} (attempt {}/{}); retrying in {:?}",
                        label,
                        status.as_u16(),
                        attempt + 1,
                        MAX_HTTP_RETRIES,
                        delay
                    ));
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "Gemini request {} failed (HTTP {}): {}",
                        label,
                        status,
                        body.trim()
                    ),
                    retry_after,
                ));
            }

            return resp
                .json()
                .await
                .with_context(|| format!("Failed to parse Gemini {} response", label));
        }
    }

    /// GET a JSON resource from the official Gemini Developer API using an
    /// `x-goog-api-key` header.
    pub(super) async fn get_json_api_key<T: DeserializeOwned>(
        &self,
        url: &str,
        api_key: &str,
        label: &str,
    ) -> Result<T> {
        let resp = self
            .send_with_retry(
                |client| {
                    client
                        .get(url)
                        .header("x-goog-api-key", api_key)
                        .header(reqwest::header::CONTENT_TYPE, "application/json")
                },
                url,
            )
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
            anyhow::bail!("Gemini {} failed (HTTP {}): {}", label, status, body.trim());
        }

        resp.json()
            .await
            .with_context(|| format!("Failed to parse Gemini {} response", label))
    }

    pub(super) async fn get_operation<T: DeserializeOwned>(&self, name: &str) -> Result<T> {
        let tokens = gemini_auth::load_or_refresh_tokens().await?;
        let url = format!("{}/{}", Self::base_url(), name.trim_start_matches('/'));
        let resp = self
            .send_with_retry(
                |client| {
                    client
                        .get(&url)
                        .bearer_auth(&tokens.access_token)
                        .header(reqwest::header::CONTENT_TYPE, "application/json")
                },
                &url,
            )
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = jcode_base::util::http_error_body(resp, "HTTP error").await;
            anyhow::bail!(
                "Gemini operation lookup failed (HTTP {}): {}",
                status,
                body.trim()
            );
        }

        resp.json()
            .await
            .context("Failed to parse Gemini operation response")
    }
}
