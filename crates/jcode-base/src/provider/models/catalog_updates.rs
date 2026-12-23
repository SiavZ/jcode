// Purpose: Populate configured limits and scoped catalogs, finish background refreshes and publish availability changes.
// Invariants: Reject endpoint drift before a platform request. Empty updates retain observed models and every started refresh releases its guard.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/hydration_tests.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// └── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
use super::model_catalog_state::persist_scoped_model_catalog;
use super::*;

pub fn persist_openai_model_catalog(catalog: &OpenAIModelCatalog) {
    persist_openai_model_catalog_for_scope(&current_openai_account_scope(), catalog);
}

pub fn persist_openai_model_catalog_for_scope(scope: &str, catalog: &OpenAIModelCatalog) {
    persist_scoped_model_catalog(
        OPENAI_MODEL_CATALOG_CACHE_FILE,
        scope,
        &catalog.available_models,
        &catalog.context_limits,
        &catalog.reasoning_efforts,
        &catalog.service_tiers,
        SystemTime::now(),
    );
}

pub fn persist_anthropic_model_catalog(catalog: &AnthropicModelCatalog) {
    persist_anthropic_model_catalog_for_scope(&current_anthropic_catalog_scope(), catalog);
}

pub fn persist_anthropic_model_catalog_for_scope(scope: &str, catalog: &AnthropicModelCatalog) {
    // Use the same model-specific ladder as the picker, excluding swarm:
    // swarm is a local orchestration mode, not a model capability.
    let reasoning_efforts = catalog
        .available_models
        .iter()
        .filter_map(|model| {
            let efforts: Vec<String> = jcode_provider_core::anthropic_selectable_efforts(model)
                .into_iter()
                .filter(|effort| *effort != "swarm")
                .map(str::to_owned)
                .collect();
            (!efforts.is_empty()).then(|| (model.clone(), efforts))
        })
        .collect();
    persist_scoped_model_catalog(
        ANTHROPIC_MODEL_CATALOG_CACHE_FILE,
        scope,
        &catalog.available_models,
        &catalog.context_limits,
        &reasoning_efforts,
        &HashMap::new(),
        SystemTime::now(),
    );
}

/// Populate the context limit cache from API-provided model data.
/// Called once at startup when OpenAI OAuth credentials are available.
pub fn populate_context_limits(models: HashMap<String, usize>) {
    if let Ok(mut cache) = CONTEXT_LIMIT_CACHE.write() {
        for (model, limit) in models {
            crate::logging::info(&format!(
                "Context limit cache: {} = {}k",
                model,
                limit / 1000
            ));
            cache.insert(model, limit);
        }
    }
}

/// Populate the context limit cache from named provider model configs in the
/// user's config file.
///
/// Custom OpenAI-compatible providers that lack a usable `/v1/models` endpoint
/// rely on per-model `context_window` config. That value is honored by the
/// provider instance's own `context_window()` method, but every other
/// resolution path (TUI info widget, compaction budget, model switching) goes
/// through the global [`CONTEXT_LIMIT_CACHE`] via
/// [`context_limit_for_model_with_provider`]. Seed that cache here so the
/// configured limit is respected globally instead of falling back to
/// [`DEFAULT_CONTEXT_LIMIT`].
pub fn populate_context_limits_from_config() {
    populate_context_limits_from_config_value(crate::config::config());
}

/// Seed the global context-limit cache from an explicit config reference.
///
/// Runtime model specs reach the lookup in several shapes, so each configured
/// model is seeded under every key the lookup can normalize to (issue #421):
/// - the bare lowercased id (`qwen3.6-35b-a2000-128k`);
/// - the slash base (`x.gguf` for `/opt/models/x.gguf`), because
///   `model_id_for_capability_lookup` reduces slash-containing ids to their
///   final segment;
/// - the profile-qualified spec (`cachyai-a2000:qwen3.6-35b-a2000-128k`),
///   because session-restored models keep the `<profile>:` routing prefix and
///   non-slash qualified specs are looked up verbatim.
pub fn populate_context_limits_from_config_value(cfg: &crate::config::Config) {
    let mut limits = HashMap::new();
    for (profile_id, provider_cfg) in cfg.providers.iter() {
        for model in &provider_cfg.models {
            let Some(limit) = model.context_window else {
                continue;
            };
            for key in config_context_limit_cache_keys(profile_id, &model.id) {
                limits.insert(key, limit);
            }
        }
    }
    if !limits.is_empty() {
        populate_context_limits(limits);
    }
}

/// Cache keys under which a configured per-model `context_window` must be
/// discoverable so every runtime lookup shape resolves to it. See
/// [`populate_context_limits_from_config_value`].
pub(crate) fn config_context_limit_cache_keys(profile_id: &str, model_id: &str) -> Vec<String> {
    let id = model_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Vec::new();
    }
    let mut keys = vec![id.clone()];
    let slash_base = jcode_provider_core::model_id::slash_base(&id).to_string();
    if slash_base != id && !slash_base.is_empty() {
        keys.push(slash_base);
    }
    let profile = profile_id.trim().to_ascii_lowercase();
    if !profile.is_empty() {
        keys.push(format!("{profile}:{id}"));
    }
    keys
}

/// Populate the account-available model list (called once at startup from the Codex API).
pub fn populate_account_models(slugs: Vec<String>) {
    populate_account_models_for_scope(&current_openai_account_scope(), slugs);
}

pub fn populate_anthropic_models(slugs: Vec<String>) {
    populate_anthropic_models_for_scope(&current_anthropic_catalog_scope(), slugs);
}

pub fn populate_account_models_for_scope(scope: &str, slugs: Vec<String>) {
    if !slugs.is_empty() {
        let mut normalized = HashSet::new();
        for slug in slugs {
            let slug = normalize_model_id(&slug);
            if !slug.is_empty() {
                normalized.insert(slug);
            }
        }
        if normalized.is_empty() {
            return;
        }

        let mut sorted: Vec<String> = normalized.iter().cloned().collect();
        sorted.sort();
        crate::logging::info(&format!(
            "Account available models [{}]: {}",
            scope,
            sorted.join(", ")
        ));
        OPENAI_MODEL_CATALOG_SERVICE.replace_scope_models(
            scope,
            normalized.clone(),
            SystemTime::now(),
        );
        OPENAI_MODEL_CATALOG_SERVICE.note_attempt(scope);
        for model in &normalized {
            OPENAI_MODEL_CATALOG_SERVICE.clear_runtime_model_unavailable(scope, model);
        }
        crate::bus::Bus::global().publish_models_updated();
    }
}

pub fn populate_anthropic_models_for_scope(scope: &str, slugs: Vec<String>) {
    if slugs.is_empty() {
        return;
    }

    let mut normalized = HashSet::new();
    for slug in slugs {
        let slug = normalize_model_id(&slug);
        if !slug.is_empty() {
            normalized.insert(slug);
        }
    }
    if normalized.is_empty() {
        return;
    }

    let mut sorted: Vec<String> = normalized.iter().cloned().collect();
    sorted.sort();
    crate::logging::info(&format!(
        "Anthropic available models [{}]: {}",
        scope,
        sorted.join(", ")
    ));
    ANTHROPIC_MODEL_CATALOG_SERVICE.replace_scope_models(scope, normalized, SystemTime::now());
    crate::bus::Bus::global().publish_models_updated();
}

/// Catalog scopes of every saved Claude account, as the account routes read them.
fn saved_anthropic_account_scopes() -> Vec<(String, String)> {
    crate::auth::claude::list_accounts()
        .unwrap_or_else(|error| {
            crate::logging::debug(&format!("Could not list saved Claude accounts: {error}"));
            Vec::new()
        })
        .into_iter()
        .map(|account| {
            let scope = format!("oauth::{}", account.label);
            (account.label, scope)
        })
        .collect()
}

pub fn should_refresh_saved_anthropic_model_catalogs() -> bool {
    saved_anthropic_account_scopes()
        .iter()
        .any(|(_, scope)| should_refresh_anthropic_model_catalog_for_scope(scope))
}

/// Refresh the catalog of every saved Claude account except `runtime_scope`,
/// which the calling runtime refreshes itself. The picker offers all saved
/// accounts, so each needs its own list, not only the active one. A failing
/// account keeps its last good catalog and does not fail the others.
pub async fn refresh_saved_anthropic_model_catalogs(runtime_scope: &str, force: bool) {
    refresh_saved_anthropic_model_catalogs_with(runtime_scope, force, |label| async move {
        let token = crate::auth::claude_code::fresh_access_token_for_account(&label).await?;
        fetch_anthropic_model_catalog_oauth(&token).await
    })
    .await;
}

pub(crate) async fn refresh_saved_anthropic_model_catalogs_with<F>(
    runtime_scope: &str,
    force: bool,
    fetch: impl Fn(String) -> F,
) where
    F: std::future::Future<Output = Result<AnthropicModelCatalog>>,
{
    let refreshes = saved_anthropic_account_scopes()
        .into_iter()
        .filter(|(_, scope)| {
            scope != runtime_scope
                && if force {
                    begin_forced_anthropic_model_catalog_refresh_for_scope(scope)
                } else {
                    begin_anthropic_model_catalog_refresh_for_scope(scope)
                }
        })
        .map(|(label, scope)| {
            let request = fetch(label.clone());
            async move {
                match request.await {
                    Ok(catalog) => {
                        persist_anthropic_model_catalog_for_scope(&scope, &catalog);
                        populate_context_limits_for_scope("claude", &scope, catalog.context_limits);
                        populate_anthropic_models_for_scope(&scope, catalog.available_models);
                    }
                    Err(error) => crate::logging::warn(&format!(
                        "Claude model catalog refresh failed for account '{label}'; keeping cached list: {error:#}"
                    )),
                }
                finish_anthropic_model_catalog_refresh_for_scope(&scope);
            }
        });
    futures::future::join_all(refreshes).await;
}

/// Refresh the OpenAI model catalog in the background.
///
/// `is_chatgpt_mode` is the authoritative discriminator for which endpoint to
/// hit and must come from the loaded credential's shape
/// (`OpenAIProvider::is_chatgpt_mode`), never from sniffing the token string or
/// the requested credential *intent*. ChatGPT/Codex OAuth sessions use the
/// `backend-api/codex/models` endpoint; platform API keys (`sk-*`) use
/// `api.openai.com/v1/models`, which rejects Codex tokens (and vice versa) with
/// a 401.
pub fn refresh_openai_model_catalog_in_background(
    access_token: String,
    is_chatgpt_mode: bool,
    context: &'static str,
) {
    let scope = openai_catalog_scope_for_credential(is_chatgpt_mode, &access_token);
    refresh_openai_model_catalog_in_background_for_scope(
        access_token,
        is_chatgpt_mode,
        context,
        scope,
    );
}

/// Refresh a catalog for a captured credential scope, never the global active login.
pub fn refresh_openai_model_catalog_in_background_for_scope(
    access_token: String,
    is_chatgpt_mode: bool,
    context: &'static str,
    scope: String,
) {
    let endpoint = crate::provider::openai::resolve_api_base();
    refresh_openai_model_catalog_in_background_at_endpoint(
        access_token,
        is_chatgpt_mode,
        context,
        scope,
        endpoint,
    );
}

/// Refresh the endpoint captured by a native runtime when it was constructed.
pub fn refresh_openai_model_catalog_in_background_at_endpoint(
    access_token: String,
    is_chatgpt_mode: bool,
    context: &'static str,
    scope: String,
    endpoint: String,
) {
    if access_token.trim().is_empty() {
        finish_openai_model_catalog_refresh_for_scope(&scope);
        return;
    }

    let use_platform_api = !is_chatgpt_mode;
    // Caller scopes may have been captured before an await. Fail closed if the
    // effective endpoint changed rather than putting data in the wrong snapshot.
    if use_platform_api
        && scope != openai_catalog_scope_for_endpoint(false, &access_token, &endpoint)
    {
        finish_openai_model_catalog_refresh_for_scope(&scope);
        return;
    }

    tokio::spawn(async move {
        let refresh_result = if use_platform_api {
            fetch_openai_api_key_model_catalog_at_endpoint(&access_token, &endpoint).await
        } else {
            fetch_openai_model_catalog(&access_token).await
        };
        match refresh_result {
            Ok(catalog)
                if !catalog.available_models.is_empty() || !catalog.context_limits.is_empty() =>
            {
                crate::logging::info(&format!(
                    "Refreshed OpenAI model catalog ({}{}): {} available, {} with context limits",
                    context,
                    if use_platform_api {
                        ", platform-api"
                    } else {
                        ", codex-api"
                    },
                    catalog.available_models.len(),
                    catalog.context_limits.len()
                ));
                persist_openai_model_catalog_for_scope(&scope, &catalog);
                if !catalog.context_limits.is_empty() {
                    populate_context_limits_for_scope("openai", &scope, catalog.context_limits);
                }
                if !catalog.available_models.is_empty() {
                    populate_account_models_for_scope(&scope, catalog.available_models);
                }
            }
            Ok(_) => {
                crate::logging::info(&format!(
                    "Codex models API refresh returned no model catalog data ({})",
                    context
                ));
            }
            Err(e) => {
                crate::logging::info(&format!(
                    "Failed to refresh OpenAI model catalog from {} ({}): {}",
                    if use_platform_api {
                        "platform API"
                    } else {
                        "Codex API"
                    },
                    context,
                    e
                ));
            }
        }
        note_openai_model_catalog_refresh_attempt_for_scope(&scope);
        finish_openai_model_catalog_refresh_for_scope(&scope);
    });
}

pub fn record_model_unavailable_for_account(model: &str, reason: &str) {
    record_model_unavailable_for_scope(&current_openai_account_scope(), model, reason);
}

pub fn record_model_unavailable_for_scope(scope: &str, model: &str, reason: &str) {
    let model = normalize_model_id(model);
    if model.is_empty() {
        return;
    }
    OPENAI_MODEL_CATALOG_SERVICE.record_runtime_model_unavailable(scope, &model, reason);
    crate::provider::bump_catalog_generation();
}

pub fn clear_model_unavailable_for_account(model: &str) {
    clear_model_unavailable_for_scope(&current_openai_account_scope(), model);
}

pub fn clear_model_unavailable_for_scope(scope: &str, model: &str) {
    let model = normalize_model_id(model);
    if model.is_empty() {
        return;
    }
    if OPENAI_MODEL_CATALOG_SERVICE.clear_runtime_model_unavailable(scope, &model) {
        crate::provider::bump_catalog_generation();
    }
}
