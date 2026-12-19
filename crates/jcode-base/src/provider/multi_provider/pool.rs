// Purpose: Revalidate approved billing identities and select eligible fallback prompts in priority order.
// Invariants: Filter by context, model suitability and pool membership before ranking. Preserve explicit account pins and configured credential modes.
// Outbound module/file tree:
// crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/usage.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// └── crates/jcode-base/src/provider/tests/pool_targets.rs
use super::*;

impl MultiProvider {
    /// Check the exact billing identity again when a countdown expires. A
    /// removed login or a newly excluded account must never be selected.
    pub fn is_failover_route_pool_approved(route: &str) -> bool {
        let Some((method, model)) = route.split_once(':') else {
            return false;
        };
        let provider = match method.split('@').next().unwrap_or(method) {
            "openai" | "openai-oauth" | "openai-api" | "openai-api-key" => "openai",
            "claude" | "claude-oauth" | "claude-api" | "anthropic-api" | "anthropic-api-key" => {
                "claude"
            }
            "https" => "antigravity",
            "code-assist-oauth" => "gemini",
            "jcode-subscription" => "jcode",
            "grok-build" | "grok-build-acp" => "grok-build",
            other => other,
        };
        if !models::is_agent_model_for_failover(model, provider) {
            return false;
        }
        let key = if let Some((method, label)) = method.split_once('@') {
            let provider = match method {
                "openai-oauth" => "openai",
                "claude-oauth" => "claude",
                _ => return false,
            };
            let labels = saved_account_labels(provider);
            let kind = if provider == "openai" {
                AccountProviderKind::OpenAi
            } else {
                AccountProviderKind::Claude
            };
            if !labels.iter().any(|saved| saved == label)
                || account_exhausted(kind, label).is_some()
                || !saved_account_can_serve_model(provider, label, model)
                || models::provider_unavailability_detail_for_account_label(provider, Some(label))
                    .is_some()
                // The runtime cooldown expires after minutes, but a quota
                // window can stay spent for days. Skip straight past logins
                // whose last known usage is still exhausted.
                || crate::usage::account_known_exhausted(
                    if provider == "claude" {
                        crate::usage::MultiAccountProviderKind::Anthropic
                    } else {
                        crate::usage::MultiAccountProviderKind::OpenAI
                    },
                    label,
                )
            {
                return false;
            }
            crate::auth::account_pool::account_key(provider, Some(label))
        } else {
            match method {
                "openai-api" | "openai-api-key" => "openai-api".to_owned(),
                "claude-api" | "anthropic-api" | "anthropic-api-key" => "anthropic-api".to_owned(),
                "https" => "antigravity".to_owned(),
                "code-assist-oauth" => "gemini".to_owned(),
                "jcode-subscription" => "jcode".to_owned(),
                "grok-build" | "grok-build-acp" => "grok-build".to_owned(),
                // Unqualified OAuth routes do not identify a billing account.
                "openai" | "claude" | "openai-oauth" | "claude-oauth" => return false,
                other => other.to_owned(),
            }
        };
        if !key.contains(':')
            && models::provider_unavailability_detail_for_account_label(&key, None).is_some()
        {
            return false;
        }
        let api_key = if key.ends_with("-api") {
            true
        } else if key.contains(':') {
            false
        } else {
            let Some(login) = crate::provider_catalog::login_providers()
                .iter()
                .find(|login| login.id == key)
            else {
                return false;
            };
            login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey
        };
        let default = crate::auth::account_pool::default_member(&key, api_key);
        let pool = crate::auth::account_pool::AccountPool::load();
        if key == "gemini" {
            // The native runtime can switch to a metered key after the countdown starts.
            return pool.is_member(&key, false)
                && !auth::gemini::uses_api_key()
                && auth::gemini::has_cached_auth()
                && auth::AuthStatus::check_fast().gemini == auth::AuthState::Available;
        }
        !pool.excluded.contains(&key) && pool.is_member(&key, default)
    }

    pub(in crate::provider) fn cross_provider_pool_prompt(
        &self,
        from: ActiveProvider,
        _to: ActiveProvider,
        reason: String,
        chars: usize,
        tokens: usize,
    ) -> Option<ProviderFailoverPrompt> {
        self.pool_prompt_before_priority(from, reason, chars, tokens, None)
    }

    pub(in crate::provider) fn pool_prompt_before_priority(
        &self,
        from: ActiveProvider,
        reason: String,
        chars: usize,
        tokens: usize,
        cutoff: Option<u32>,
    ) -> Option<ProviderFailoverPrompt> {
        let from_provider = Self::provider_key(from);
        // This window's account (its pin, else the login it resolved to).
        let from_label = self.selected_account_for_provider(from).or_else(|| {
            self.provider_uses_oauth_accounts(from)
                .then(|| account_kind(from).and_then(|kind| self.session_account_label(kind)))
                .flatten()
        });
        let source_key = match from {
            ActiveProvider::OpenAI if from_label.is_none() => "openai-api".to_owned(),
            ActiveProvider::Claude if from_label.is_none() => "anthropic-api".to_owned(),
            _ => crate::auth::account_pool::account_key(from_provider, from_label.as_deref()),
        };
        let pool = crate::auth::account_pool::AccountPool::load();
        let source_default = !source_key.ends_with("-api");
        if pool.excluded.contains(&source_key) || !pool.is_member(&source_key, source_default) {
            return None;
        }
        let mut candidates: Vec<(String, ActiveProvider, String, String)> = Vec::new();
        // Preserve the current model when rotating to another saved account.
        // This path never consults or mutates the global active login.
        let context_only = jcode_provider_core::classify_failover_error_message(&reason)
            == jcode_provider_core::FailoverDecision::RetryNextProvider;
        let required_context = if context_only {
            tokens.max(self.context_window().saturating_add(1))
        } else {
            tokens
        };
        let openai_context_limit = models::openai_route_context_limit_resolver();
        // Use the same eligibility policy for saved-account and catalog
        // candidates, without leaking Codex capacity into API-key routes.
        let model_fits = |model: &str, provider: &str, api_method: &str| {
            let limit = if provider == "openai" {
                openai_context_limit(model, api_method)
            } else {
                models::context_limit_for_model_with_provider(model, Some(provider))
            };
            models::is_agent_model_for_failover(model, provider)
                && limit.is_some_and(|limit| limit >= required_context)
        };
        if let Some(current) = from_label
            .as_deref()
            .filter(|_| !context_only && self.account_failover_enabled())
        {
            let method = if from == ActiveProvider::OpenAI {
                "openai-oauth"
            } else {
                "claude-oauth"
            };
            for label in saved_account_labels(from_provider)
                .into_iter()
                .filter(|label| label != current)
            {
                let spec = format!("{method}@{label}:{}", self.model());
                if Self::is_failover_route_pool_approved(&spec)
                    && model_fits(&self.model(), from_provider, &format!("{method}@{label}"))
                {
                    candidates.push((
                        crate::auth::account_pool::account_key(from_provider, Some(&label)),
                        from,
                        spec,
                        format!(
                            "{} ({})",
                            Self::provider_label(from),
                            crate::auth::account_store::provider_account_name(
                                Self::provider_key(from),
                                &label
                            )
                        ),
                    ));
                }
            }
        }
        for route in self
            .model_routes()
            .into_iter()
            .filter(|route| route.available)
        {
            let selection = jcode_provider_core::RouteSelection::from_model_route(&route);
            let spec = selection.routed_model_spec();
            if !Self::is_failover_route_pool_approved(&spec) {
                continue;
            }
            let target_provider = match &selection.runtime_key {
                jcode_provider_core::RuntimeKey::ClaudeOAuth
                | jcode_provider_core::RuntimeKey::AnthropicApiKey => ActiveProvider::Claude,
                jcode_provider_core::RuntimeKey::OpenAIOAuth
                | jcode_provider_core::RuntimeKey::OpenAIApiKey => ActiveProvider::OpenAI,
                jcode_provider_core::RuntimeKey::Copilot => ActiveProvider::Copilot,
                jcode_provider_core::RuntimeKey::Gemini
                | jcode_provider_core::RuntimeKey::CodeAssistOAuth => ActiveProvider::Gemini,
                jcode_provider_core::RuntimeKey::Cursor => ActiveProvider::Cursor,
                jcode_provider_core::RuntimeKey::Bedrock => ActiveProvider::Bedrock,
                jcode_provider_core::RuntimeKey::Antigravity => ActiveProvider::Antigravity,
                jcode_provider_core::RuntimeKey::OpenRouter => ActiveProvider::OpenRouter,
                _ => continue,
            };
            if !model_fits(
                &route.model,
                Self::provider_key(target_provider),
                &route.api_method,
            ) || route.detail.contains("no tools")
            {
                continue;
            }
            if target_provider == from && (context_only || !self.account_failover_enabled()) {
                continue;
            }
            let label = jcode_provider_core::oauth_account_label(&route.api_method);
            let target_key = match target_provider {
                ActiveProvider::OpenAI if label.is_none() => "openai-api".to_owned(),
                ActiveProvider::Claude if label.is_none() => "anthropic-api".to_owned(),
                _ => crate::auth::account_pool::account_key(
                    Self::provider_key(target_provider),
                    label,
                ),
            };
            let display = label
                .map(|label| {
                    format!(
                        "{} ({})",
                        Self::provider_label(target_provider),
                        crate::auth::account_store::provider_account_name(
                            Self::provider_key(target_provider),
                            label
                        )
                    )
                })
                .unwrap_or_else(|| {
                    if target_key.ends_with("-api") {
                        format!("{} API key", Self::provider_label(target_provider))
                    } else {
                        Self::provider_label(target_provider).to_owned()
                    }
                });
            candidates.push((target_key, target_provider, spec, display));
        }
        let mut keys = vec![(source_key.clone(), true)];
        for (key, _, _, _) in &candidates {
            if !keys.iter().any(|(existing, _)| existing == key) {
                keys.push((key.clone(), true));
            }
        }
        // Reconsider recovered accounts ahead of the failed source before metered routes.
        let order = pool.partition(&keys).0;
        let configured_model = crate::config::Config::load().provider.default_model;
        let target = order
            .into_iter()
            .filter(|key| *key != source_key && cutoff.is_none_or(|tier| pool.priority(key) < tier))
            .find_map(|key| {
                let group: Vec<_> = candidates
                    .iter()
                    .filter(|(candidate, _, _, _)| candidate.as_str() == key)
                    .collect();
                let first = *group.first()?;
                let current_model = self.model();
                if !context_only
                    && first.1 == from
                    && let Some(preserved) = group
                        .iter()
                        .find(|candidate| candidate_model(candidate) == current_model)
                {
                    return Some(*preserved);
                }
                // Shared router rule: an explicitly configured default is the
                // user's own choice and wins; otherwise newest generation.
                if let Some(configured) = configured_model.as_deref()
                    && let Some(preferred) = group
                        .iter()
                        .find(|candidate| candidate_matches_configured_model(candidate, configured))
                {
                    return Some(*preferred);
                }
                let models: Vec<&str> = group
                    .iter()
                    .map(|candidate| candidate_model(candidate))
                    .collect();
                if let Some(preferred) = crate::auth::lifecycle::preferred_model_for_provider(
                    Self::provider_key(first.1),
                    &models,
                ) && let Some(flagship) = group
                    .iter()
                    .find(|candidate| candidate_model(candidate) == preferred)
                {
                    return Some(*flagship);
                }
                if let Some(best) = group
                    .iter()
                    .filter(|candidate| {
                        jcode_provider_core::model_generation_rank(candidate_model(candidate))
                            != usize::MAX
                    })
                    .min_by_key(|candidate| {
                        jcode_provider_core::model_generation_rank(candidate_model(candidate))
                    })
                {
                    return Some(*best);
                }
                // Capacity is eligibility, not quality. Never pick an unknown
                // model by maximum context, catalog position or lexical order.
                None
            })?;
        let mut prompt = self.build_failover_prompt(from, target.1, reason, chars, tokens);
        prompt.target_route = Some(target.2.clone());
        prompt.to_label = target.3.clone();
        if let Some(label) = from_label {
            prompt.from_label = format!(
                "{} ({})",
                Self::provider_label(from),
                crate::auth::account_store::provider_account_name(Self::provider_key(from), &label)
            );
        }
        Some(prompt)
    }
}

fn candidate_model(candidate: &(String, ActiveProvider, String, String)) -> &str {
    candidate
        .2
        .split_once(':')
        .map(|(_, model)| model)
        .unwrap_or("")
}

fn candidate_matches_configured_model(
    candidate: &(String, ActiveProvider, String, String),
    configured: &str,
) -> bool {
    let configured = configured.trim();
    if candidate_model(candidate) == configured {
        return true;
    }
    let Some((method, model)) = configured.split_once(':') else {
        return false;
    };
    let Some((candidate_method, candidate_model)) = candidate.2.split_once(':') else {
        return false;
    };
    // A routed default is a credential preference too. OAuth/API modes must
    // match, and a saved-account pin may not leak to another billing identity.
    jcode_provider_core::ModelRouteApiMethod::parse(method)
        == jcode_provider_core::ModelRouteApiMethod::parse(candidate_method)
        && jcode_provider_core::oauth_account_label(method).is_none_or(|label| {
            jcode_provider_core::oauth_account_label(candidate_method) == Some(label)
        })
        && candidate_model == model
}
