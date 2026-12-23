// Purpose: Build configured GET or POST requests and map response pointers to search results.
// Invariants: Validate endpoints and header sources, mark credentials sensitive and remove URLs from transport diagnostics.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/websearch/custom.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── crates/jcode-app-core/src/tool/websearch/custom/tests.rs
// ├── crates/jcode-app-core/src/tool/websearch/results.rs
// ├── crates/jcode-config-types/src/web_search.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── external: anyhow [runtime]
// ├── external: configured [runtime]
// ├── external: reqwest [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/websearch/custom.rs
// ├── crates/jcode-app-core/src/tool/websearch.rs
// └── crates/jcode-app-core/src/tool/websearch/custom/tests.rs
use super::results::SearchResult;
use crate::config::{CustomWebSearchConfig, CustomWebSearchMethod};
use anyhow::Result;
use serde_json::{Value, json};

fn validate_custom(config: &CustomWebSearchConfig) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(&config.endpoint)
        .map_err(|_| anyhow::anyhow!("Custom search endpoint must be an absolute HTTP(S) URL"))?;
    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "Custom search endpoint must be an absolute HTTP(S) URL"
    );
    anyhow::ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Custom search endpoint must not contain userinfo; use headers or header_env"
    );
    anyhow::ensure!(
        url.fragment().is_none(),
        "Custom search endpoint must not contain a fragment"
    );
    anyhow::ensure!(
        !config.query_param.trim().is_empty(),
        "Custom search query_param must not be empty"
    );
    if let Some(count) = &config.count_param {
        anyhow::ensure!(
            !count.trim().is_empty() && count != &config.query_param,
            "Custom search count_param must be nonempty and different from query_param"
        );
    }
    anyhow::ensure!(
        config.body.is_object(),
        "Custom search body must be a JSON object"
    );
    for (name, pointer) in [
        ("results_pointer", &config.results_pointer),
        ("title_pointer", &config.title_pointer),
        ("url_pointer", &config.url_pointer),
        ("snippet_pointer", &config.snippet_pointer),
    ] {
        let mut chars = pointer.chars();
        let mut valid = pointer.is_empty() || pointer.starts_with('/');
        while let Some(c) = chars.next() {
            if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
                valid = false;
            }
        }
        anyhow::ensure!(valid, "Custom search {name} must be a valid JSON pointer");
    }
    Ok(url)
}

fn custom_request(
    client: &reqwest::Client,
    config: &CustomWebSearchConfig,
    query: &str,
    count: usize,
    env: impl Fn(&str) -> Option<String>,
) -> Result<reqwest::Request> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let mut url = validate_custom(config)?;
    let mut params = config.params.clone();
    let mut body = config.body.clone();
    match config.method {
        CustomWebSearchMethod::Get => {
            params.insert(config.query_param.clone(), query.into());
            if let Some(name) = &config.count_param {
                params.insert(name.clone(), count.to_string());
            }
        }
        CustomWebSearchMethod::Post => {
            body[&config.query_param] = json!(query);
            if let Some(name) = &config.count_param {
                body[name] = json!(count);
            }
        }
    }
    // Configured parameters replace endpoint query keys, rather than producing
    // ambiguous duplicate keys. Preserve other endpoint parameters.
    let existing: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !params.contains_key(k.as_ref()))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_query(None);
    if !existing.is_empty() || !params.is_empty() {
        url.query_pairs_mut()
            .extend_pairs(existing)
            .extend_pairs(params);
    }
    let mut headers = HeaderMap::new();
    for (name, value) in &config.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
            anyhow::anyhow!("Custom search headers contains an invalid header name")
        })?;
        let mut value = HeaderValue::from_str(value).map_err(|_| {
            anyhow::anyhow!("Custom search headers contains an invalid header value")
        })?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    for (name, variable) in &config.header_env {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
            anyhow::anyhow!("Custom search header_env contains an invalid header name")
        })?;
        anyhow::ensure!(
            !variable.is_empty() && !variable.contains(['=', '\0']),
            "Custom search header_env contains an invalid environment variable name"
        );
        let value = env(variable)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("Custom search header_env variable {variable} is missing or empty")
            })?;
        let mut value = HeaderValue::from_str(&value).map_err(|_| {
            anyhow::anyhow!("Custom search header_env contains an invalid header value")
        })?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    let builder = match config.method {
        CustomWebSearchMethod::Get => client.get(url),
        CustomWebSearchMethod::Post => client.post(url).json(&body),
    };
    builder
        .headers(headers)
        .build()
        .map_err(|e| anyhow::anyhow!("Custom search request failed: {}", e.without_url()))
}

#[cfg(test)]
async fn search_custom(
    config: &CustomWebSearchConfig,
    query: &str,
    count: usize,
) -> Result<Vec<SearchResult>> {
    let client = crate::tool::session_http::client("", crate::tool::session_http::Profile::Custom)?;
    search_custom_with_client(&client, config, query, count).await
}

pub(super) async fn search_custom_with_client(
    client: &reqwest::Client,
    config: &CustomWebSearchConfig,
    query: &str,
    count: usize,
) -> Result<Vec<SearchResult>> {
    // The selected profile preserves the no-redirect policy and 30s timeout.
    let request = custom_request(client, config, query, count, |name| {
        match jcode_env::var(name) {
            Ok(value) => Some(value),
            Err(error) => {
                // The request builder returns the missing-credential error to the
                // caller. Record why resolution failed without exposing credentials.
                let reason = match error {
                    std::env::VarError::NotPresent => "not set",
                    std::env::VarError::NotUnicode(_) => "not valid Unicode",
                };
                crate::logging::warn(&format!(
                    "Custom search credential variable {name} is {reason}"
                ));
                None
            }
        }
    })?;
    let response = client
        .execute(request)
        .await
        .map_err(crate::tool::session_http::transport_error)?;
    anyhow::ensure!(
        response.status().is_success(),
        "Custom search failed with HTTP status {}",
        response.status()
    );
    let body: Value = response.json().await.map_err(|e| {
        anyhow::anyhow!(
            "Custom search response is not valid JSON: {}",
            e.without_url()
        )
    })?;
    parse_custom_results(&body, config, count)
}

fn parse_custom_results(
    body: &Value,
    config: &CustomWebSearchConfig,
    count: usize,
) -> Result<Vec<SearchResult>> {
    let items = body
        .pointer(&config.results_pointer)
        .and_then(Value::as_array)
        .ok_or_else(|| {
            anyhow::anyhow!("Custom search results_pointer must resolve to a JSON array")
        })?;
    Ok(items
        .iter()
        .filter_map(|item| {
            let url = item.pointer(&config.url_pointer)?.as_str()?.trim();
            if url.is_empty() {
                return None;
            }
            let title = item
                .pointer(&config.title_pointer)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(url);
            let snippet = item
                .pointer(&config.snippet_pointer)
                .and_then(Value::as_str)
                .unwrap_or("");
            Some(SearchResult {
                title: title.into(),
                url: url.into(),
                snippet: snippet.into(),
            })
        })
        .take(count)
        .collect())
}

#[cfg(test)]
mod tests;
