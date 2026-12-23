// Purpose: Select the core provider and model discovery names exposed through the provider module.
// Invariants: Keep the public provider paths stable and leave internal catalog storage and refresh helpers private.
// Outbound module/file tree:
// crates/jcode-base/src/provider/exports.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/exports.rs
// └── crates/jcode-base/src/provider/mod.rs
pub use jcode_provider_core::attempt_tracker;
pub use jcode_provider_core::cli_provider_arg_for_session_key;
pub use jcode_provider_core::{
    ALL_CLAUDE_MODELS, ALL_OPENAI_MODELS, CHATGPT_WEB_MODEL, CHEAPNESS_REFERENCE_INPUT_TOKENS,
    CHEAPNESS_REFERENCE_OUTPUT_TOKENS, CredentialMode, DEFAULT_CONTEXT_LIMIT, EventStream,
    JCODE_USER_AGENT, ModelCapabilities, ModelCatalogRefreshSummary, ModelRoute,
    ModelRouteApiMethod, NativeCompactionResult, NativeToolResult, NativeToolResultSender,
    PremiumMode, Provider, RouteBillingKind, RouteCheapnessEstimate, RouteCostConfidence,
    RouteCostSource, RouteSelection, RuntimeKey, SimpleCompletionUsage, claude_code_api_method,
    claude_code_model_spec, dedupe_model_routes, explicit_model_provider_prefix,
    fresh_transport_client, grok_build_model_spec, inferred_reasoning_efforts,
    is_chatgpt_web_model, model_name_for_provider, normalize_copilot_model_name,
    oauth_account_label, provider_from_model_key, reasoning::default_reasoning_effort,
    shared_http_client, summarize_model_catalog_refresh,
};
pub use jcode_provider_core::{AccountPin, AccountProviderKind, AccountScope};
pub use jcode_provider_core::{
    FallbackPickOptions, error_looks_like_credential_failure, model_route_provider_labels_match,
    normalize_model_route_provider_label, pick_next_fallback_route,
    pick_next_fallback_route_with_options,
};
pub use jcode_provider_core::{ProviderFailoverPrompt, parse_failover_prompt_message};

pub use super::catalog_routes::{
    append_simplified_anthropic_model_routes, claude_code_routes_for,
    named_provider_model_supports_chat, remote_current_openai_compatible_route_for_model,
    remote_model_is_server_copilot_only, remote_model_routes_fallback,
    remote_model_routes_lightweight_fallback, remote_model_should_offer_copilot_route,
    remote_openai_compatible_route_for_model, simplified_model_routes_for_picker,
};
pub use super::models::begin_forced_anthropic_model_catalog_refresh_for_scope;
pub use super::models::{
    AccountModelAvailability, AccountModelAvailabilityState, AnthropicModelCatalog,
    ModelCatalogHttpStatus, OpenAIModelCatalog, anthropic_catalog_scope_for_endpoint,
    anthropic_catalog_scope_for_route, begin_anthropic_model_catalog_refresh,
    begin_anthropic_model_catalog_refresh_for_scope, begin_openai_model_catalog_refresh,
    cached_anthropic_model_ids, cached_anthropic_model_ids_for_scope,
    cached_context_limit_for_model, cached_context_limit_for_scope, cached_openai_model_ids,
    cached_openai_reasoning_efforts, clear_all_model_unavailability_for_account,
    clear_all_provider_unavailability_for_account,
    clear_claude_provider_unavailability_for_account_label, clear_model_unavailable_for_account,
    clear_openai_provider_unavailability_for_account_label, clear_provider_unavailable_for_account,
    clear_provider_unavailable_for_label, context_limit_for_model,
    context_limit_for_model_in_scope, context_limit_for_model_with_provider,
    fetch_anthropic_model_catalog, fetch_anthropic_model_catalog_oauth,
    fetch_openai_api_key_model_catalog, fetch_openai_api_key_model_catalog_at_endpoint,
    fetch_openai_context_limits, fetch_openai_model_catalog,
    finish_anthropic_model_catalog_refresh_for_scope, finish_openai_model_catalog_refresh,
    format_account_model_availability_detail, get_best_available_openai_model,
    is_model_available_for_account, is_transient_model_access_message, known_anthropic_model_ids,
    known_anthropic_model_ids_for_scope, known_openai_model_ids, model_availability_for_account,
    model_unavailability_detail_for_account, note_openai_model_catalog_refresh_attempt,
    openai_platform_api_key_configured, persist_anthropic_model_catalog,
    persist_anthropic_model_catalog_for_scope, persist_openai_model_catalog,
    populate_account_models, populate_anthropic_models, populate_anthropic_models_for_scope,
    populate_context_limits, populate_context_limits_for_scope,
    populate_context_limits_from_config, populate_context_limits_from_config_value,
    provider_for_model, provider_for_model_with_hint, provider_unavailability_detail_for_account,
    provider_unavailability_detail_for_account_label, record_model_unavailable_for_account,
    record_provider_unavailable_for_account, record_provider_unavailable_for_account_label,
    refresh_openai_model_catalog_in_background, refresh_saved_anthropic_model_catalogs,
    resolve_model_capabilities, should_refresh_anthropic_model_catalog,
    should_refresh_anthropic_model_catalog_for_scope, should_refresh_openai_model_catalog,
    should_refresh_saved_anthropic_model_catalogs,
};
pub use super::models::{
    begin_openai_model_catalog_refresh_for_scope, cached_openai_model_ids_for_scope,
    cached_openai_reasoning_efforts_for_scope, cached_openai_service_tiers_for_scope,
    clear_model_unavailable_for_scope, finish_openai_model_catalog_refresh_for_scope,
    get_best_available_openai_model_for_scope, known_openai_model_ids_for_scope,
    model_availability_for_scope, openai_catalog_scope_for_credential,
    openai_catalog_scope_for_endpoint, persist_openai_model_catalog_for_scope,
    populate_account_models_for_scope, record_model_unavailable_for_scope,
    refresh_openai_model_catalog_in_background_at_endpoint,
    refresh_openai_model_catalog_in_background_for_scope,
    should_refresh_openai_model_catalog_for_scope,
};
pub use super::route_builders::{
    build_anthropic_oauth_route, build_chatgpt_web_route, build_copilot_route,
    build_openai_api_key_route, build_openai_oauth_route, build_openrouter_auto_route,
    build_openrouter_endpoint_route, build_openrouter_fallback_provider_route,
    is_listable_model_name, listable_model_names_from_routes, openrouter_catalog_model_id,
};
