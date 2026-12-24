// Purpose: Adapt the shared compatible runtime to Grok Build model selection, streaming and authorization refresh.
// Invariants: Preserve route identity and upstream attribution and retry unauthorized turns only once before output.
// Outbound module/file tree:
// crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// └── external: futures [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/tests.rs
// ├── crates/jcode-provider-grok-build-runtime/src/tests/chat_proxy.rs
// └── src/cli/startup/provider_runtimes.rs
//! Grok Build (Grok CLI subscription) provider over direct HTTPS.
//!
//! Requests go straight to the Grok CLI chat proxy
//! (`https://cli-chat-proxy.grok.com/v1`, OpenAI-compatible chat completions)
//! using the Grok CLI OIDC session from `$GROK_HOME/auth.json` /
//! `~/.grok/auth.json`, presenting the official Grok CLI client identity (see
//! `jcode_base::auth::grok_build`). No `grok` subprocess is ever launched.
//!
//! Streaming, request building, and SSE parsing reuse the OpenAI-compatible
//! runtime. Jcode owns tool execution. This wrapper adds the Grok Build route
//! identity, model selection, and a single refresh-and-retry on HTTP 401.
//!
//! Actual response model attribution is forwarded unchanged from the shared
//! OpenAI-compatible parser's upstream `model` field. When the proxy omits
//! that field, attribution remains unresolved. The selected model and catalog
//! must never be used to synthesize `StreamEvent::ResolvedModel`.
#![deny(unsafe_code)]

use anyhow::{Result, bail};
use async_trait::async_trait;
use futures::{Stream, StreamExt};
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use jcode_provider_core::{EventStream, ModelCatalogRefreshSummary, ModelRoute, Provider};
use jcode_provider_openrouter_runtime::{GROK_BUILD_MODELS, OpenRouterProvider};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};

/// Last-resort default when the catalog has no recognizable flagship.
pub const DEFAULT_MODEL: &str = "grok-4.6";

/// Newest flagship in the Grok Build catalog, ranked by the same policy as
/// post-login selection, so adding a newer model to `GROK_BUILD_MODELS` moves
/// the default without touching this crate.
pub fn default_model() -> String {
    jcode_base::auth::lifecycle::preferred_model_for_provider("grok-build", GROK_BUILD_MODELS)
        .unwrap_or_else(|| DEFAULT_MODEL.to_string())
}
const ROUTE_PREFIX: &str = "grok-build:";
/// Stable route api_method (kept for saved sessions and `/model` routing).
pub const ROUTE_API_METHOD: &str = "grok-build-acp";

#[derive(Clone)]
pub struct GrokBuildProvider {
    inner: Arc<OpenRouterProvider>,
}

impl GrokBuildProvider {
    pub fn new() -> Self {
        Self::with_model(&default_model())
    }

    pub fn with_model(model: &str) -> Self {
        Self {
            inner: Arc::new(OpenRouterProvider::new_grok_build_subscription(
                normalize_model(model).unwrap_or(DEFAULT_MODEL),
            )),
        }
    }

    async fn complete_once(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
    ) -> Result<EventStream> {
        // The chat proxy is stateless per request: always send full history.
        self.inner.complete(messages, tools, system, None).await
    }
}

impl Default for GrokBuildProvider {
    fn default() -> Self {
        Self::new()
    }
}

fn normalize_model(model: &str) -> Option<&str> {
    let model = model.trim();
    let model = model.strip_prefix(ROUTE_PREFIX).unwrap_or(model).trim();
    (!model.is_empty()).then_some(model)
}

/// Whether an error from the chat proxy means the bearer token was rejected.
fn is_unauthorized_text(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("status: 401")
        || (text.contains("401")
            && (text.contains("unauthorized")
                || text.contains("invalid or expired credentials")
                || text.contains("unauthenticated")))
}

fn is_unauthorized_item(item: &Result<StreamEvent>) -> bool {
    match item {
        Err(error) => is_unauthorized_text(&format!("{error:#}")),
        Ok(StreamEvent::Error { message, .. }) => is_unauthorized_text(message),
        _ => false,
    }
}

/// Emits the inner stream, but if the first error is a 401 before any model
/// output, forces a token refresh and replays the request once.
struct AuthRetryStream {
    inner: EventStream,
    retry: Option<Box<dyn FnOnce() -> RetryFuture + Send>>,
    pending: Option<RetryFuture>,
    saw_output: bool,
}

type RetryFuture = Pin<Box<dyn Future<Output = Result<EventStream>> + Send>>;

fn produces_output(event: &StreamEvent) -> bool {
    matches!(
        event,
        StreamEvent::TextDelta(_)
            | StreamEvent::TextSuffixReplace { .. }
            | StreamEvent::ThinkingDelta(_)
            | StreamEvent::ToolUseStart { .. }
            | StreamEvent::ToolInputDelta(_)
    )
}

impl Stream for AuthRetryStream {
    type Item = Result<StreamEvent>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Some(pending) = this.pending.as_mut() {
                match pending.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Ok(stream)) => {
                        this.pending = None;
                        this.inner = stream;
                    }
                    Poll::Ready(Err(error)) => {
                        this.pending = None;
                        return Poll::Ready(Some(Err(error)));
                    }
                }
            }
            match this.inner.poll_next_unpin(cx) {
                Poll::Ready(Some(item)) => {
                    if !this.saw_output
                        && is_unauthorized_item(&item)
                        && let Some(retry) = this.retry.take()
                    {
                        this.pending = Some(retry());
                        continue;
                    }
                    if let Ok(event) = &item
                        && produces_output(event)
                    {
                        this.saw_output = true;
                    }
                    return Poll::Ready(Some(item));
                }
                other => return other,
            }
        }
    }
}

#[async_trait]
impl Provider for GrokBuildProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let first = self.complete_once(messages, tools, system).await;
        let provider = self.clone();
        let messages = messages.to_vec();
        let tools = tools.to_vec();
        let system = system.to_string();
        let retry = move || -> RetryFuture {
            Box::pin(async move {
                jcode_base::auth::grok_build::bearer_token(true).await?;
                provider.complete_once(&messages, &tools, &system).await
            })
        };
        let inner = match first {
            Ok(stream) => stream,
            // Already retried once: return the replayed stream as-is.
            Err(error) if is_unauthorized_text(&format!("{error:#}")) => return retry().await,
            Err(error) => return Err(error),
        };
        Ok(Box::pin(AuthRetryStream {
            inner,
            retry: Some(Box::new(retry)),
            pending: None,
            saw_output: false,
        }))
    }

    fn name(&self) -> &str {
        "grok-build"
    }

    fn display_name(&self) -> String {
        "Grok Build".to_string()
    }

    fn model(&self) -> String {
        self.inner.model()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let Some(model) = normalize_model(model) else {
            bail!("Grok Build model cannot be empty");
        };
        self.inner.set_model(model)
    }

    fn available_models_display(&self) -> Vec<String> {
        self.inner.available_models_display()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.available_models_display()
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        self.available_models_display()
            .into_iter()
            .map(|model| ModelRoute {
                catalog_metadata: None,
                model,
                provider: "Grok Build".to_string(),
                api_method: ROUTE_API_METHOD.to_string(),
                available: true,
                detail: "Grok Build subscription via the Grok CLI chat proxy (HTTPS)".to_string(),
                usage: None,
                cheapness: None,
            })
            .collect()
    }

    async fn prefetch_models(&self) -> Result<()> {
        match self.inner.prefetch_models().await {
            Err(error) if is_unauthorized_text(&format!("{error:#}")) => {
                jcode_base::auth::grok_build::bearer_token(true).await?;
                self.inner.prefetch_models().await
            }
            result => result,
        }
    }

    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        match self.inner.refresh_model_catalog().await {
            Err(error) if is_unauthorized_text(&format!("{error:#}")) => {
                jcode_base::auth::grok_build::bearer_token(true).await?;
                self.inner.refresh_model_catalog().await
            }
            result => result,
        }
    }

    fn active_auth_method_label(&self) -> Option<&'static str> {
        Some("Grok Build subscription login")
    }

    fn handles_tools_internally(&self) -> bool {
        false
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn supports_image_input(&self) -> bool {
        self.inner.supports_image_input()
    }

    fn context_window(&self) -> usize {
        self.inner.context_window()
    }

    fn transport(&self) -> Option<String> {
        Some("HTTPS (SSE)".to_string())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self::with_model(&self.model()))
    }
}

#[cfg(test)]
mod tests;
