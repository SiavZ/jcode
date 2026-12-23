// Purpose: Resolve known native models, account availability, context capacity and safe agent fallback choices.
// Invariants: Prefer scoped observations, distinguish unknown from unavailable and exclude unsuitable media and internal models from agent fallback.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/provider/tests/profile_catalog.rs
// └── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
use super::*;

pub fn known_anthropic_model_ids() -> Vec<String> {
    let api = cached_anthropic_model_ids_for_scope(&anthropic_catalog_scope_for_route(false))
        .or_else(|| {
            crate::provider::anthropic::load_anthropic_api_key()
                .is_ok()
                .then(anthropic_static_model_ids)
        });
    let oauth = cached_anthropic_model_ids_for_scope(&anthropic_catalog_scope_for_route(true))
        .or_else(|| {
            auth::claude::load_credentials()
                .is_ok()
                .then(anthropic_static_model_ids)
        });
    if api.is_none() && oauth.is_none() {
        return anthropic_static_model_ids();
    }
    let mut models = api.unwrap_or_default();
    models.extend(oauth.unwrap_or_default());
    models.sort();
    models.dedup();
    models
}

pub fn known_anthropic_model_ids_for_scope(scope: &str) -> Vec<String> {
    cached_anthropic_model_ids_for_scope(scope).unwrap_or_else(anthropic_static_model_ids)
}

/// True when an OpenAI platform API key is configured (env or openai.env).
/// Deliberately a direct credential probe: routing/list decisions must not
/// populate the process-global cached `AuthStatus` snapshot as a side effect
/// (callers like `known_openai_model_ids` run before auth fixtures/state are
/// finalized, and a poisoned cache misreports every subsequent route).
pub fn openai_platform_api_key_configured() -> bool {
    crate::provider_catalog::load_api_key_from_env_or_config("OPENAI_API_KEY", "openai.env")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

/// Every OpenAI model reachable through any configured credential: the union of
/// the ChatGPT/Codex OAuth catalog and the platform API-key catalog. Used where
/// no specific credential is selected yet (route listing, runtime-less
/// validation). A runtime validating its own credential should use
/// [`known_openai_model_ids_for_scope`].
pub fn known_openai_model_ids() -> Vec<String> {
    let oauth = cached_openai_model_ids();
    let api = configured_openai_api_key_catalog_scope()
        .and_then(|scope| cached_openai_model_ids_for_scope(&scope));
    let models = match (oauth, api) {
        (None, None) => openai_static_model_ids(),
        (oauth, api) => {
            let mut models = oauth.unwrap_or_default();
            for model in api.unwrap_or_default() {
                if !models.contains(&model) {
                    models.push(model);
                }
            }
            models
        }
    };
    finish_known_openai_model_ids(models)
}

/// OpenAI models valid for one credential's catalog scope (see
/// [`openai_catalog_scope_for_credential`]).
pub fn known_openai_model_ids_for_scope(scope: &str) -> Vec<String> {
    finish_known_openai_model_ids(
        cached_openai_model_ids_for_scope(scope).unwrap_or_else(openai_static_model_ids),
    )
}

fn finish_known_openai_model_ids(mut models: Vec<String>) -> Vec<String> {
    models.retain(|model| !jcode_provider_core::is_chatgpt_web_model(model));
    for model in crate::provider::chatgpt_web::cached_models() {
        if !models.contains(&model.model) {
            models.push(model.model);
        }
    }
    // GPT Pro models never appear in the ChatGPT/Codex OAuth catalog (they are
    // platform-API-only), so a live OAuth catalog must not hide them when the
    // user has an OPENAI_API_KEY that can actually reach them.
    if openai_platform_api_key_configured() {
        for pro in OPENAI_API_ONLY_PRO_MODELS {
            if !models.iter().any(|model| model == pro) {
                models.push((*pro).to_string());
            }
        }
    }
    models
}

fn runtime_model_unavailability(scope: &str, model: &str) -> Option<RuntimeModelUnavailability> {
    let model = normalize_model_id(model);
    if model.is_empty() {
        return None;
    }
    OPENAI_MODEL_CATALOG_SERVICE.runtime_model_unavailability(scope, &model)
}

fn account_snapshot_model_available(scope: &str, model: &str) -> Option<bool> {
    if !OPENAI_MODEL_CATALOG_SERVICE.is_fresh(scope) {
        return None;
    }
    let key = normalize_model_id(model);
    if key.is_empty() {
        return None;
    }
    OPENAI_MODEL_CATALOG_SERVICE.contains_model(scope, &key)
}

fn account_models_observed_at(scope: &str) -> Option<SystemTime> {
    OPENAI_MODEL_CATALOG_SERVICE.observed_at(scope)
}

pub fn model_unavailability_detail_for_account(model: &str) -> Option<String> {
    let availability = model_availability_for_account(model);
    format_account_model_availability_detail(&availability)
}

/// Check if a model is available for the current account.
/// Returns None when availability is currently unknown (e.g. stale/missing snapshot).
/// Returns Some(true) when available and Some(false) when unavailable.
pub fn is_model_available_for_account(model: &str) -> Option<bool> {
    match model_availability_for_account(model).state {
        AccountModelAvailabilityState::Available => Some(true),
        AccountModelAvailabilityState::Unavailable => Some(false),
        AccountModelAvailabilityState::Unknown => None,
    }
}

pub fn model_availability_for_account(model: &str) -> AccountModelAvailability {
    model_availability_for_scope(&current_openai_account_scope(), model)
}

/// Availability of `model` within one credential's catalog scope (see
/// [`openai_catalog_scope_for_credential`]).
pub fn model_availability_for_scope(scope: &str, model: &str) -> AccountModelAvailability {
    if jcode_provider_core::is_chatgpt_web_model(model) {
        let entry = crate::provider::chatgpt_web::find_model(model);
        let available = entry.as_ref().is_some_and(|entry| entry.available);
        return AccountModelAvailability {
            state: if available {
                AccountModelAvailabilityState::Available
            } else {
                AccountModelAvailabilityState::Unknown
            },
            reason: if available {
                None
            } else {
                Some(
                    entry
                        .map(|entry| entry.detail)
                        .unwrap_or_else(|| "requires verified ChatGPT browser session".to_string()),
                )
            },
            source: "browser-session",
            observed_at: None,
        };
    }

    if let Some(runtime) = runtime_model_unavailability(scope, model)
        && !is_transient_model_access_message(&runtime.reason.to_ascii_lowercase())
    {
        return AccountModelAvailability {
            state: AccountModelAvailabilityState::Unavailable,
            reason: Some(runtime.reason),
            source: "runtime-error",
            observed_at: Some(runtime.observed_at),
        };
    }

    // GPT Pro models are platform-API-only: the ChatGPT/Codex OAuth account
    // snapshot never contains them, so judging them against it would report
    // "not available for your account" to every OAuth user who also has a
    // perfectly working OPENAI_API_KEY. Key presence is the real signal.
    if is_openai_api_only_pro_model(model) {
        return if openai_platform_api_key_configured() {
            AccountModelAvailability {
                state: AccountModelAvailabilityState::Available,
                reason: None,
                source: "api-key",
                observed_at: None,
            }
        } else {
            AccountModelAvailability {
                state: AccountModelAvailabilityState::Unavailable,
                reason: Some(
                    "requires an OpenAI platform API key (OPENAI_API_KEY); \
                     not available via ChatGPT/Codex OAuth"
                        .to_string(),
                ),
                source: "api-key",
                observed_at: None,
            }
        };
    }

    if !OPENAI_MODEL_CATALOG_SERVICE.is_fresh(scope) {
        return AccountModelAvailability {
            state: AccountModelAvailabilityState::Unknown,
            reason: Some("availability snapshot is stale".to_string()),
            source: "account-snapshot",
            observed_at: account_models_observed_at(scope),
        };
    }

    match account_snapshot_model_available(scope, model) {
        Some(true) => AccountModelAvailability {
            state: AccountModelAvailabilityState::Available,
            reason: None,
            source: "account-snapshot",
            observed_at: account_models_observed_at(scope),
        },
        Some(false) => AccountModelAvailability {
            state: AccountModelAvailabilityState::Unavailable,
            reason: Some("not available for your account".to_string()),
            source: "account-snapshot",
            observed_at: account_models_observed_at(scope),
        },
        None => AccountModelAvailability {
            state: AccountModelAvailabilityState::Unknown,
            reason: Some("no availability snapshot yet".to_string()),
            source: "account-snapshot",
            observed_at: account_models_observed_at(scope),
        },
    }
}

/// Get the best available OpenAI model using the shared flagship preference.
/// Returns None if no dynamic model list has been fetched yet. Last-good disk
/// snapshots remain useful while a refresh is pending or offline.
pub fn get_best_available_openai_model() -> Option<String> {
    get_best_available_openai_model_for_scope(&current_openai_account_scope())
}

pub fn get_best_available_openai_model_for_scope(scope: &str) -> Option<String> {
    let models: Vec<String> = cached_openai_model_ids_for_scope(scope)?
        .into_iter()
        .filter(|model| runtime_model_unavailability(scope, model).is_none())
        .collect();
    let candidates: Vec<&str> = models.iter().map(String::as_str).collect();
    crate::auth::lifecycle::preferred_model_for_provider("openai", &candidates)
        .or_else(|| best_fallback_agent_model(models))
}

/// When no curated flagship matches, never default to whatever sorts first:
/// Codex catalogs also list internal models such as `codex-auto-review`.
fn best_fallback_agent_model(models: Vec<String>) -> Option<String> {
    models
        .into_iter()
        .find(|model| is_agent_model_for_failover(model, "openai"))
}

#[test]
fn openai_fallback_skips_internal_catalog_models() {
    let models = |m: &[&str]| m.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        best_fallback_agent_model(models(&["codex-auto-review", "gpt-6-luna"])).as_deref(),
        Some("gpt-6-luna")
    );
    assert_eq!(
        best_fallback_agent_model(models(&["codex-auto-review"])),
        None
    );
}

/// Return the context window size in tokens for a given model, if known.
///
/// First checks the dynamic cache (populated from the Codex backend API at startup),
/// then falls back to hardcoded defaults.
pub fn context_limit_for_model(model: &str) -> Option<usize> {
    context_limit_for_model_with_provider(model, None)
}

pub fn context_limit_for_model_with_provider(
    model: &str,
    provider_hint: Option<&str>,
) -> Option<usize> {
    // ChatGPT web routes are not API models: the GPT-6 family fallback below
    // (1M) is wrong for them. The account catalog knows the real window
    // (Instant 52K, minis 137K, Thinking 262K, Pro 410K).
    if jcode_provider_core::is_chatgpt_web_model(model)
        && let Some(tokens) = crate::provider::chatgpt_web::context_tokens(model, None)
    {
        return Some(tokens);
    }
    context_limit_for_model_with_provider_and_cache(model, provider_hint, |id| {
        catalog_metadata::current_native_context_limit(id, provider_hint).or_else(|| {
            CONTEXT_LIMIT_CACHE
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(id)
                .copied()
        })
    })
}

pub fn resolve_model_capabilities(model: &str, provider_hint: Option<&str>) -> ModelCapabilities {
    let provider = provider_for_model_with_hint(model, provider_hint).map(str::to_string);
    let context_window = context_limit_for_model_with_provider(model, provider_hint);
    ModelCapabilities {
        provider,
        context_window,
    }
}

/// Automatic agent failover is narrower than manual model selection. A model
/// appearing in an account's catalog is not evidence that it can run an agent
/// turn: platform catalogs also advertise video, audio and embedding models.
/// Accept curated/frontier agent models, plus versioned GPT variants so an
/// explicitly configured new release need not wait for the bundled order.
/// Unrecognized catalogs remain available for manual selection, not failover.
pub(in crate::provider) fn is_agent_model_for_failover(model: &str, provider: &str) -> bool {
    let normalized = normalize_model_id(model);
    if !crate::provider::is_listable_model_name(&normalized) || normalized.contains("[web]") {
        return false;
    }
    if provider == "bedrock" {
        return crate::provider::bedrock::BedrockProvider::model_supports_tools(model);
    }
    let base = jcode_provider_core::model_id::slash_base(&normalized);
    // These GPT specializations do not implement the normal agent tool API.
    if base
        .split('-')
        .any(|token| matches!(token, "instruct" | "search" | "research"))
    {
        return false;
    }
    if crate::auth::lifecycle::ranked_flagship_for_provider(provider, &[model]).is_some() {
        return true;
    }
    matches!(provider, "openai" | "copilot" | "cursor" | "openrouter")
        && base
            .strip_prefix("gpt-")
            .and_then(|version| version.chars().next())
            .is_some_and(|first| first.is_ascii_digit())
}
