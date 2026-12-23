// Purpose: Try configured search backends with session clients and render the first nonempty result set.
// Invariants: Skip native engines, deduplicate fallbacks and permit the Bing API only for a primary Bing request.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/websearch.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── crates/jcode-app-core/src/tool/websearch/custom.rs
// ├── crates/jcode-app-core/src/tool/websearch/results.rs
// ├── crates/jcode-app-core/src/tool/websearch_kagi.rs
// ├── crates/jcode-app-core/src/tool/websearch_tests.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-config-types/src/web_search.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: Bing [runtime]
// ├── external: DuckDuckGo [runtime]
// ├── external: SearXNG [runtime]
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/websearch.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// └── crates/jcode-app-core/src/tool/websearch_tests.rs
use super::{Tool, ToolContext, ToolOutput};
use crate::config::WebSearchEngine;
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "websearch_kagi.rs"]
mod kagi;

/// Web search using configured local HTTP backends.
pub struct WebSearchTool {
    client: reqwest::Client,
}

impl WebSearchTool {
    pub fn new() -> Self {
        Self {
            client: crate::provider::shared_http_client(),
        }
    }
}

#[derive(Deserialize)]
struct WebSearchInput {
    query: String,
    #[serde(default)]
    num_results: Option<usize>,
}

mod custom;
mod results;
use custom::search_custom_with_client;
use results::*;

#[derive(Clone, Copy)]
struct BingSearchOptions<'a> {
    market: &'a str,
    configured_api_key: Option<&'a str>,
    api_key_env: &'a str,
}

struct BackendClients<'a> {
    custom: &'a reqwest::Client,
    kagi: &'a reqwest::Client,
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "websearch"
    }

    fn description(&self) -> &str {
        jcode_message_types::provider_native::LOCAL_WEBSEARCH_DESCRIPTION
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["query"],
            "properties": {
                "intent": super::intent_schema_property(),
                "query": {
                    "type": "string",
                    "description": "Search query."
                },
                "num_results": {
                    "type": "integer",
                    "description": "Max results."
                }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        use super::session_http::{self, Profile};
        let params: WebSearchInput = serde_json::from_value(input)?;
        let num_results = params.num_results.unwrap_or(8).min(20);

        let config = crate::config::config();
        let engines =
            local_engine_order(config.websearch.engine, &config.websearch.fallback_engines);

        let mut profiles = vec![Profile::Shared];
        if engines.contains(&WebSearchEngine::Custom) {
            profiles.push(Profile::Custom);
        }
        if engines.contains(&WebSearchEngine::Kagi) {
            profiles.push(Profile::Kagi);
        }
        let clients = session_http::clients(&ctx.session_id, &profiles)?;
        let tool = Self {
            client: clients[0].clone(),
        };
        let custom_client = &clients[profiles
            .iter()
            .position(|p| *p == Profile::Custom)
            .unwrap_or(0)];
        let kagi_client = &clients[profiles
            .iter()
            .position(|p| *p == Profile::Kagi)
            .unwrap_or(0)];
        let market = &config.websearch.bing_market;
        let mut last_error = None;
        let mut results = Vec::new();
        for (index, engine) in engines.into_iter().enumerate() {
            let allow_bing_api = index == 0;
            match tool
                .search_with_engine(
                    BackendClients {
                        custom: custom_client,
                        kagi: kagi_client,
                    },
                    engine,
                    &params.query,
                    num_results,
                    BingSearchOptions {
                        market,
                        configured_api_key: config.websearch.bing_api_key.as_deref(),
                        api_key_env: &config.websearch.bing_api_key_env,
                    },
                    allow_bing_api,
                )
                .await
            {
                Ok(found) => {
                    if !found.is_empty() {
                        results = found;
                        break;
                    }
                }
                Err(err) => last_error = Some(err),
            }
        }

        if results.is_empty()
            && let Some(err) = last_error
        {
            return Err(err);
        }

        if results.is_empty() {
            return Ok(ToolOutput::new(format!(
                "No results found for: {}",
                params.query
            )));
        }

        let mut output = format!("Search results for: {}\n\n", params.query);

        for (i, result) in results.iter().enumerate() {
            output.push_str(&format!(
                "{}. **{}**\n   {}\n   {}\n\n",
                i + 1,
                result.title,
                result.url,
                result.snippet
            ));
        }

        Ok(ToolOutput::new(output))
    }
}

impl WebSearchTool {
    async fn search_with_engine(
        &self,
        clients: BackendClients<'_>,
        engine: WebSearchEngine,
        query: &str,
        num_results: usize,
        bing: BingSearchOptions<'_>,
        allow_bing_api: bool,
    ) -> Result<Vec<SearchResult>> {
        match engine {
            WebSearchEngine::Duckduckgo => self.search_duckduckgo(query, num_results).await,
            WebSearchEngine::Bing => {
                self.search_bing(query, num_results, bing, allow_bing_api)
                    .await
            }
            WebSearchEngine::Searxng => self.search_searxng(query, num_results).await,
            WebSearchEngine::Kagi => {
                let config = crate::config::config();
                kagi::search(
                    clients.kagi,
                    query,
                    num_results,
                    &config.websearch.kagi_api_key_env,
                )
                .await
            }
            WebSearchEngine::Custom => {
                let config = crate::config::config();
                let custom = config.websearch.custom.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Custom search requires [websearch.custom] configuration")
                })?;
                search_custom_with_client(clients.custom, custom, query, num_results).await
            }
            // Provider-native search never reaches the local tool: engine order
            // filters it out. Kept for exhaustiveness.
            WebSearchEngine::Native => Ok(Vec::new()),
        }
    }

    async fn search_duckduckgo(
        &self,
        query: &str,
        num_results: usize,
    ) -> Result<Vec<SearchResult>> {
        // DuckDuckGo's HTML endpoint now serves an anti-bot "anomaly" challenge
        // (HTTP 202, no results) for plain GET requests. Submitting the query as
        // a POST form, the same way the real HTML page does, still returns the
        // standard results markup with a 200.
        let response = self
            .client
            .post("https://html.duckduckgo.com/html/")
            .header(
                reqwest::header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            )
            .header(reqwest::header::ACCEPT, "text/html,application/xhtml+xml")
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .form(&[("q", query), ("kl", "us-en")])
            .send()
            .await
            .map_err(super::session_http::transport_error)?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!(
                "Search failed with status: {}",
                response.status()
            ));
        }

        let body = response
            .text()
            .await
            .map_err(super::session_http::transport_error)?;
        let results = parse_ddg_results(&body, num_results);
        if results.is_empty()
            && let Some(reason) = detect_anti_bot_page(&body)
        {
            return Err(anyhow::anyhow!(
                "DuckDuckGo served an anti-bot challenge page ({reason}) instead of \
                 results. This is commonly caused by TLS fingerprinting or IP \
                 reputation on Linux. Falling back to another engine if configured."
            ));
        }

        Ok(results)
    }

    async fn search_bing(
        &self,
        query: &str,
        num_results: usize,
        options: BingSearchOptions<'_>,
        allow_api: bool,
    ) -> Result<Vec<SearchResult>> {
        if allow_api {
            if let Some(api_key) = options
                .configured_api_key
                .filter(|key| !key.trim().is_empty())
            {
                return self
                    .search_bing_api(query, num_results, options.market, api_key)
                    .await;
            }
            if let Ok(api_key) = jcode_env::var(options.api_key_env)
                && !api_key.trim().is_empty()
            {
                return self
                    .search_bing_api(query, num_results, options.market, &api_key)
                    .await;
            }
        }

        self.search_bing_html(query, num_results, options.market)
            .await
    }

    async fn search_bing_api(
        &self,
        query: &str,
        num_results: usize,
        market: &str,
        api_key: &str,
    ) -> Result<Vec<SearchResult>> {
        let response = self
            .client
            .get("https://api.bing.microsoft.com/v7.0/search")
            .query(&[
                ("q", query),
                ("count", &num_results.to_string()),
                ("mkt", market),
            ])
            .header("Ocp-Apim-Subscription-Key", api_key)
            .send()
            .await
            .map_err(super::session_http::transport_error)?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!(
                "Bing API search failed with status: {}",
                response.status()
            ));
        }

        Ok(parse_bing_api_results(
            response
                .json()
                .await
                .map_err(super::session_http::transport_error)?,
            num_results,
        ))
    }

    async fn search_bing_html(
        &self,
        query: &str,
        num_results: usize,
        market: &str,
    ) -> Result<Vec<SearchResult>> {
        let url = format!(
            "https://www.bing.com/search?q={}&mkt={}",
            urlencoding::encode(query),
            urlencoding::encode(market)
        );

        let response = self
            .client
            .get(&url)
            .header(
                reqwest::header::USER_AGENT,
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36",
            )
            .send()
            .await
            .map_err(super::session_http::transport_error)?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!(
                "Bing search failed with status: {}",
                response.status()
            ));
        }

        let body = response
            .text()
            .await
            .map_err(super::session_http::transport_error)?;
        let results = parse_bing_html_results(&body, num_results);
        if results.is_empty()
            && let Some(reason) = detect_anti_bot_page(&body)
        {
            return Err(anyhow::anyhow!(
                "Bing served an anti-bot challenge page ({reason}) instead of results."
            ));
        }

        Ok(results)
    }

    /// Query a user-configured SearXNG instance via its JSON API. SearXNG is a
    /// self-hostable metasearch engine; because the request goes to an instance
    /// the user controls (or a public one they trust), it sidesteps the TLS
    /// fingerprinting / IP-reputation blocks that DuckDuckGo and Bing apply to
    /// scraped requests on some hosts (see issue #270).
    async fn search_searxng(&self, query: &str, num_results: usize) -> Result<Vec<SearchResult>> {
        let config = crate::config::config();
        let base = config
            .websearch
            .searxng_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .map(|u| u.to_string())
            .or_else(|| {
                match jcode_env::var(&config.websearch.searxng_url_env) {
                    Ok(url) => Some(url).filter(|u| !u.trim().is_empty()),
                    Err(std::env::VarError::NotPresent) => None,
                    Err(std::env::VarError::NotUnicode(_)) => {
                        // Report the configuration problem, not its potentially secret bytes.
                        crate::logging::warn(
                            "SearXNG URL environment variable is not valid Unicode",
                        );
                        None
                    }
                }
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "SearXNG engine selected but no instance URL configured. Set \
                     `websearch.searxng_url` in your config or the {} environment \
                     variable to a SearXNG base URL (e.g. https://searx.example.org).",
                    config.websearch.searxng_url_env
                )
            })?;

        let endpoint = format!("{}/search", base.trim_end_matches('/'));
        let response = self
            .client
            .get(&endpoint)
            .query(&[("q", query), ("format", "json")])
            .header(
                reqwest::header::USER_AGENT,
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36",
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(super::session_http::transport_error)?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!(
                "SearXNG search failed with status {} (endpoint: {endpoint}). \
                 Ensure the instance has the JSON format enabled in its settings.",
                response.status()
            ));
        }

        let parsed: SearxngResponse = response.json().await.map_err(|_| {
            anyhow::anyhow!(
                "SearXNG returned a non-JSON response. The instance may have \
                 the JSON format disabled; enable `formats: [html, json]` in its settings."
            )
        })?;

        Ok(parse_searxng_results(parsed, num_results))
    }
}

/// Engines the local tool tries, in order. `native` is provider-side and never
/// runs locally: when it is preferred (e.g. the active provider has no server
/// search), the local fallbacks run, defaulting to DuckDuckGo then Bing.
fn local_engine_order(
    preferred: WebSearchEngine,
    fallbacks: &[WebSearchEngine],
) -> Vec<WebSearchEngine> {
    let mut engines: Vec<WebSearchEngine> = std::iter::once(preferred)
        .chain(fallbacks.iter().copied())
        .filter(|engine| engine.is_local())
        .collect();
    if engines.is_empty() {
        engines = vec![WebSearchEngine::Duckduckgo, WebSearchEngine::Bing];
    }
    let mut seen = std::collections::HashSet::new();
    engines.retain(|engine| seen.insert(*engine));
    engines
}

#[cfg(test)]
#[path = "websearch_tests.rs"]
mod tests;
