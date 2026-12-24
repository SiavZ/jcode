// Purpose: Define provider state, credential variants and transport identity and expose the runtime API.
// Invariants: Keep credentials instance-scoped and separate session pins from shared catalog and endpoint caches.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/issue_1056_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib_cache_breakpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/models_catalog_parse.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_request.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_pricing_deadlock_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/placeholder_default_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_catalog_backoff_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/catalog_discovery.rs
// ├── crates/jcode-base/src/provider/tests/issue_534_profile_preservation.rs
// ├── crates/jcode-base/src/provider/tests/profile_refresh.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_auth_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/issue_1056_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib_cache_breakpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_pricing_deadlock_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_stream_options_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/image_input.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_history.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/stream_recovery.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/placeholder_default_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_catalog_backoff_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
// ├── crates/jcode-schema-dialect/tests/recovery_coverage.rs
// ├── src/cli/auth_test/context_audit.rs
// ├── src/cli/startup/provider_runtimes.rs
// ├── tests/auth_login_flow.rs
// ├── tests/provider_matrix.rs
// └── tests/provider_matrix/openai_compatible_state_space.rs
#![deny(unsafe_code)]
//! OpenRouter / OpenAI-compatible provider runtime (aggregator with
//! provider-routing features, plus direct profile endpoints like DeepSeek and
//! NVIDIA NIM), moved out of `jcode-base` so provider edits compile only this
//! crate plus a binary relink instead of rebuilding the base -> app-core ->
//! tui spine. The binary's composition root registers a parameterized factory
//! with `jcode_base::provider::external::register_openrouter_factory`.
// Tests hold the std env/home serialization lock across awaits on purpose.
#![cfg_attr(test, allow(clippy::await_holding_lock))]

//! OpenRouter API provider
//!
//! Uses OpenRouter's OpenAI-compatible API to access 200+ models from various providers.
//! Models are fetched dynamically from the API and cached to disk.
//!
//! Features:
//! - Provider routing: Ranks providers using OpenRouter's endpoint API data (throughput, uptime, cost, cache support)
//! - Provider pinning: Pins to a provider per-session for cache locality; refreshes pin on cache hits
//! - Cache support: Automatically injects cache breakpoints when provider supports caching
//! - Manual pinning: Set JCODE_OPENROUTER_PROVIDER or use model@Provider syntax

use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::StreamExt;
use jcode_base::provider_catalog::{
    OPENAI_COMPAT_PROFILE, is_safe_env_file_name, is_safe_env_key_name,
    load_api_key_from_env_or_config, load_env_value_from_env_or_config,
    load_openai_compatible_profile_api_key, normalize_api_base, openai_compatible_profile_by_id,
    openai_compatible_profile_id_for_api_base, openai_compatible_profile_static_context_limits,
    openai_compatible_profile_static_models, openai_compatible_profiles,
    resolve_openai_compatible_profile,
};
use jcode_message_types::{CacheControl, ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use jcode_provider_core::{EventStream, Provider};
pub use jcode_provider_openrouter::{
    EndpointInfo, ModelInfo, ModelPricing, ModelTimestampIndex, ProviderRouting,
    all_model_timestamps, load_endpoints_disk_cache_public, load_model_pricing_disk_cache_public,
    load_model_timestamp_index, model_created_timestamp, model_created_timestamp_from_index,
};
use jcode_provider_openrouter::{
    KIMI_FALLBACK_PROVIDERS, ModelCatalogRefreshState, ModelsCache, ParsedProvider, PinSource,
    ProviderPin, current_unix_secs, known_providers, load_endpoints_disk_cache, parse_model_spec,
    save_disk_cache_with_source, save_disk_cache_with_source_for_namespace,
    save_endpoints_disk_cache,
};
use models_catalog_parse::parse_openai_compatible_models_response;
use reqwest::Client;
use reqwest::header::HeaderName;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{RwLock, mpsc};
use tokio_stream::wrappers::ReceiverStream;

mod catalog_fetch;
use catalog_fetch::fetch_models_from_api;

mod openai_compatible_runtime;

mod request_headers;
use request_headers::*;

/// OpenRouter API base URL
const DEFAULT_API_BASE: &str = "https://openrouter.ai/api/v1";
const DEFAULT_API_KEY_NAME: &str = "OPENROUTER_API_KEY";
const DEFAULT_ENV_FILE: &str = "openrouter.env";
const OPENROUTER_TRANSPORT_STATE_ENV: &str = "JCODE_OPENROUTER_TRANSPORT_STATE";

/// Default model (Claude Opus via OpenRouter). Once the live catalog loads,
/// [`OpenRouterProvider::promote_placeholder_default_model`] can replace it
/// with a newer flagship OpenRouter serves.
const DEFAULT_MODEL: &str = "anthropic/claude-opus-5.5";

/// Which model should replace the placeholder default, if any. Pure so it can
/// be tested without a network catalog.
mod default_selection;
use default_selection::select_promoted_default;

/// Soft refresh TTL for the model catalog.
///
/// We keep the 24h disk cache for resilience/offline startup, but after this
/// shorter interval we refresh in the background so new models appear quickly
/// without blocking the picker UI.
const MODEL_CATALOG_SOFT_REFRESH_SECS: u64 = 15 * 60;
/// Minimum delay between background refresh attempts.
const MODEL_CATALOG_REFRESH_RETRY_SECS: u64 = 60;
/// Standard OpenRouter catalog freshness window for the inactive-slot refresh
/// path. Matches the shared on-disk model-catalog TTL (24h).
const STANDARD_OPENROUTER_CATALOG_TTL_SECS: u64 = 24 * 60 * 60;

/// Endpoints cache TTL (1 hour) - per-model provider endpoint data
const ENDPOINTS_CACHE_TTL_SECS: u64 = 60 * 60;
const MAX_BACKGROUND_ENDPOINT_REFRESHES: usize = 8;

mod runtime_flags;
use runtime_flags::{model_catalog_enabled, parse_env_bool, provider_features_enabled};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRouterTransportState {
    /// Real OpenRouter BYOK. The provider implementation is both the runtime identity
    /// and the HTTP transport.
    OpenRouterApiKey,
    /// Jcode subscription access currently reuses the OpenRouter HTTP slot, but is
    /// not user BYOK/OpenRouter billing.
    JcodeSubscription,
    /// A direct OpenAI-compatible endpoint that needs a user key, Azure credential,
    /// or provider-profile secret while reusing the OpenRouter-compatible transport.
    DirectApiKey,
    /// A direct local/no-auth OpenAI-compatible endpoint, for example Ollama or LM Studio.
    DirectNoAuth,
}

/// Models the Grok CLI chat proxy serves to Grok Build subscribers.
pub const GROK_BUILD_MODELS: &[&str] = &["grok-4.6", "grok-4.5", "grok-code-fast-1"];
const GROK_BUILD_AUTH_LABEL: &str = "Grok Build subscription (Grok CLI OIDC)";

#[derive(Debug, Clone)]
enum ProviderAuth {
    AuthorizationBearer {
        token: String,
        label: String,
    },
    HeaderValue {
        header_name: HeaderName,
        value: String,
        label: String,
    },
    AzureEntra {
        label: String,
    },
    /// Grok Build subscription: the Grok CLI OIDC session from
    /// `~/.grok/auth.json`, resolved (and refreshed when expired) per request,
    /// plus the Grok CLI identity headers the chat proxy requires.
    GrokCli {
        label: String,
    },
    None {
        label: String,
    },
}

#[path = "lib_cache_breakpoints.rs"]
mod cache_breakpoints;
use cache_breakpoints::*;

type EndpointsCache = HashMap<String, (u64, Vec<EndpointInfo>)>;

#[derive(Debug, Default)]
struct EndpointRefreshTracker {
    in_flight: HashSet<String>,
    last_attempt_unix: HashMap<String, u64>,
}

#[path = "catalog_retry.rs"]
mod catalog_retry;

#[cfg(test)]
use catalog_retry::profile_catalog_retry_delay_secs;
pub use catalog_retry::reset_profile_catalog_refresh_tracker_for_tests;
use profile_config::*;
pub use profile_refresh::{
    maybe_schedule_openai_compatible_profile_catalog_refresh,
    maybe_schedule_standard_openrouter_catalog_refresh,
};

/// Per-instance credential resolver: constructed once, invoked at every use so
/// env-file edits take effect without a process restart (issue #1386).
type AuthResolver = Arc<dyn Fn() -> anyhow::Result<ProviderAuth> + Send + Sync>;

pub struct OpenRouterProvider {
    client: Client,
    model: Arc<RwLock<String>>,
    reasoning_effort: Arc<RwLock<Option<String>>>,
    api_base: String,
    auth: AuthResolver,
    supports_provider_features: bool,
    supports_model_catalog: bool,
    profile_id: Option<String>,
    /// The built-in Azure route uses Responses; a named profile with the same ID does not.
    builtin_azure: bool,
    /// Explicit `supports_reasoning_effort` override from named-profile config.
    /// `None` means auto-detect (deepseek profile id or DeepSeek-family model).
    reasoning_effort_support: Option<bool>,
    disable_reasoning_heuristics: bool,
    /// Per-model `(supports effort, default effort)` overrides from a named profile.
    #[allow(
        clippy::type_complexity,
        reason = "compact stored config tuple, not a new public model"
    )]
    static_reasoning_config: HashMap<String, (Option<bool>, Option<String>, Vec<String>)>,
    max_tokens: Option<u32>,
    /// Extra top-level JSON object fields merged into every chat/completions
    /// request body (e.g. NVIDIA NIM DeepSeek-V4 `chat_template_kwargs`).
    /// Resolved once at construction from named-profile config or the
    /// `JCODE_OPENAI_EXTRA_BODY` env/env-file value.
    extra_body: Option<serde_json::Map<String, Value>>,
    /// Kimi partial-mode thinking prefill seed, resolved once at construction
    /// from named-profile config or the `JCODE_KIMI_THINKING_PREFILL`
    /// env/env-file value. Sent only for Kimi-family models on non-strict
    /// OpenAI-schema endpoints (appended in `complete()`).
    thinking_prefill_seed: Option<String>,
    /// Optional character-anchor `name` for the partial-mode prefill message,
    /// resolved from named-profile config or `JCODE_KIMI_PREFILL_NAME`.
    thinking_prefill_name: Option<String>,
    /// Whether the profile's `thinking_prefill` should also be sent for
    /// non-Kimi models (explicit opt-in via named-profile config), so gateways
    /// that accept partial-mode prefills beyond Moonshot (e.g. GLM proxies)
    /// can seed their thinking too.
    thinking_prefill_non_kimi: bool,
    static_models: Vec<String>,
    static_model_config: HashMap<String, jcode_base::config::NamedProviderModelConfig>,
    static_context_limits: HashMap<String, usize>,
    /// Explicit per-model image-input capability from named-provider `models[].input`.
    /// Missing entries mean unspecified and preserve the provider-level fallback.
    static_image_input_support: HashMap<String, bool>,
    send_openrouter_headers: bool,
    /// Stable per-conversation identifier sent as `x-opencode-session` to
    /// OpenCode (Zen / Go) endpoints, which require it for routing (issue #1167).
    /// Each provider instance (and each `fork()`) gets a fresh UUID.
    conversation_id: String,
    /// Bound by the agent so a6api cache routing survives session restoration.
    cache_session_id: Mutex<Option<String>>,
    models_cache: Arc<RwLock<ModelsCache>>,
    model_catalog_refresh: Arc<Mutex<ModelCatalogRefreshState>>,
    /// Provider routing preferences
    provider_routing: Arc<RwLock<ProviderRouting>>,
    /// Pinned provider for this session (cache-aware)
    provider_pin: Arc<Mutex<Option<ProviderPin>>>,
    /// In-memory cache of per-model endpoint data
    endpoints_cache: Arc<RwLock<EndpointsCache>>,
    /// Background refresh state for per-model endpoint data
    endpoint_refresh: Arc<Mutex<EndpointRefreshTracker>>,
}

mod background_refresh;
mod catalog_cache;
mod chat_completion;
mod endpoints;
mod model_capabilities;
mod model_catalog;
mod models_catalog_parse;
mod ollama_context;
mod opencode_go_request;
mod opencode_go_responses;
#[path = "openrouter_provider_impl.rs"]
mod openrouter_provider_impl;
mod openrouter_sse_stream;
mod profile_config;
mod profile_refresh;
mod provider_routing;
mod reasoning;
mod request_options;
mod runtime_construction;
mod runtime_identity;

#[cfg(test)]
#[allow(clippy::await_holding_lock)]
#[path = "openrouter_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ollama_context_tests.rs"]
mod ollama_context_tests;

#[cfg(test)]
#[path = "openrouter_catalog_merge_tests.rs"]
mod openrouter_catalog_merge_tests;

#[cfg(test)]
#[path = "openrouter_pricing_deadlock_tests.rs"]
mod openrouter_pricing_deadlock_tests;

#[cfg(test)]
#[path = "openrouter_input_modalities_tests.rs"]
mod openrouter_input_modalities_tests;

#[cfg(test)]
#[path = "issue_1056_tests.rs"]
mod issue_1056_tests;

#[cfg(test)]
#[path = "profile_catalog_backoff_tests.rs"]
mod profile_catalog_backoff_tests;

#[cfg(test)]
mod muse_native_tests;

#[cfg(test)]
#[path = "placeholder_default_tests.rs"]
mod placeholder_default_tests;

#[cfg(test)]
mod named_chat_tests;

mod azure_responses;
