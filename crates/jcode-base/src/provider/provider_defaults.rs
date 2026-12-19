// Purpose: Register the shared provider, promote verified Bedrock defaults and resolve shared request policies.
// Invariants: Return independent forks from the global handle and promote defaults only from a real catalog.
// Outbound module/file tree:
// crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// └── crates/jcode-base/src/provider/startup/bootstrap.rs
use super::*;

/// Process-wide handle to the live agent provider.
///
/// The memory sidecar ([`crate::sidecar::Sidecar`]) needs to make small,
/// cheap model calls (rerank / relevance / extraction). It has dedicated fast
/// paths for OpenAI (codex-spark) and Claude (haiku) OAuth, but jcode also runs
/// on Copilot, Antigravity, Gemini, Cursor, Bedrock, and OpenRouter. For those
/// providers there is no standalone sidecar HTTP client, so the sidecar falls
/// back to *this* handle and dispatches through the already-working
/// [`Provider::complete_simple`] path. `Server::new` registers the active
/// provider here at startup.
static ACTIVE_PROVIDER: RwLock<Option<Arc<dyn Provider>>> = RwLock::new(None);

/// Pick the newest usable Bedrock flagship from `routes`, if it should replace
/// the placeholder default. Pure so it can be tested without AWS.
pub(super) fn bedrock_promoted_default(current: &str, routes: &[ModelRoute]) -> Option<String> {
    if current != bedrock::BedrockProvider::PLACEHOLDER_DEFAULT_MODEL {
        return None;
    }
    let usable: Vec<&str> = routes
        .iter()
        .filter(|route| route.available)
        .map(|route| route.model.as_str())
        .collect();
    crate::auth::lifecycle::preferred_model_for_provider("bedrock", &usable)
        .filter(|best| best != current)
}

pub(super) fn promote_bedrock_placeholder_default(bedrock: &bedrock::BedrockProvider) {
    // The hardcoded known list has unverified availability (newer Claude ids
    // often need an inference profile), so only promote from a real catalog.
    if !bedrock.has_catalog() {
        return;
    }
    if let Some(best) = bedrock_promoted_default(&bedrock.model(), &bedrock.model_routes()) {
        bedrock.replace_placeholder_default_model(&best);
    }
}

/// Build a Bedrock provider whose default is already the newest flagship in its
/// cached catalog, instead of the stale placeholder.
pub(crate) fn new_bedrock_provider() -> bedrock::BedrockProvider {
    let provider = bedrock::BedrockProvider::new();
    promote_bedrock_placeholder_default(&provider);
    provider
}

/// Register the live agent provider so background helpers (memory sidecar) can
/// reach whatever provider the user is actually running on. Safe to call more
/// than once; the most recent registration wins.
pub fn set_active_provider(provider: Arc<dyn Provider>) {
    *ACTIVE_PROVIDER
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(provider);
}

/// Fetch the registered active provider, if any. Returns a forked handle so the
/// caller gets an independent provider instance (per the [`Provider::fork`]
/// contract) that will not interfere with the main agent's model selection.
pub fn active_provider_fork() -> Option<Arc<dyn Provider>> {
    ACTIVE_PROVIDER
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|p| p.fork())
}
/// Effective `[provider] request_compression` policy. Unknown values fall back
/// to `Auto` (the shipped default) rather than silently disabling.
pub fn request_compression_mode() -> jcode_provider_core::request_compression::CompressionMode {
    use jcode_provider_core::request_compression::CompressionMode;
    CompressionMode::parse(&crate::config::config().provider.request_compression)
        .unwrap_or(CompressionMode::Auto)
}

/// Strip an explicit Jcode subscription prefix (`jcode:` or
/// `jcode-subscription:`) from a model spec.
pub(crate) fn jcode_subscription_model_prefix(model: &str) -> Option<&str> {
    let (prefix, rest) = model.split_once(':')?;
    let prefix = prefix.trim();
    if !(prefix.eq_ignore_ascii_case("jcode") || prefix.eq_ignore_ascii_case("jcode-subscription"))
    {
        return None;
    }
    let rest = rest.trim();
    (!rest.is_empty()).then_some(rest)
}

pub(super) async fn prefetch_openai_or_web_catalog<F>(
    openai: Option<Arc<dyn Provider>>,
    browser_refresh: F,
) -> Result<()>
where
    F: std::future::Future<Output = Result<()>>,
{
    match openai {
        Some(provider) => provider.prefetch_models().await,
        None => browser_refresh.await,
    }
}
