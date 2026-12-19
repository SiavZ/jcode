// Purpose: Recheck marked OpenAI accounts and prepare same-provider or pool recovery before retrying.
// Invariants: Only subscription usage failures qualify for rotation. Honor per-session controls and excluded source identities.
// Outbound module/file tree:
// crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// └── crates/jcode-base/src/provider/tests/quota_recheck.rs
use super::*;

impl MultiProvider {
    pub(in crate::provider) async fn revalidate_marked_openai_account(
        &self,
        provider: ActiveProvider,
        label: Option<&str>,
    ) {
        if provider == ActiveProvider::OpenAI
            && let Some(label) = label
            && (models::provider_unavailability_detail_for_account_label("openai", Some(label))
                .is_some()
                || account_exhausted(AccountProviderKind::OpenAi, label).is_some())
        {
            crate::usage::revalidate_openai_account_exhaustion(label).await;
        }
    }

    pub(in crate::provider) async fn try_same_provider_account_failover(
        &self,
        provider: ActiveProvider,
        messages: &[Message],
        tools: &[ToolDefinition],
        mode: CompletionMode<'_>,
        initial_reason: &str,
        _notes: &mut Vec<String>,
    ) -> Result<Option<EventStream>> {
        if !self.provider_uses_oauth_accounts(provider) {
            return Ok(None);
        }
        let current = self
            .selected_account_for_provider(provider)
            .or_else(|| active_account_label_for_provider(provider));
        if let (Some(label), Some(kind), Some(limit)) = (
            current.as_deref(),
            account_kind(provider),
            jcode_provider_core::classify_account_usage_limit(initial_reason),
        ) {
            record_account_exhausted(kind, label, limit.resets_at);
        }
        if provider == ActiveProvider::OpenAI
            && self.account_failover_enabled()
            && let Some(current) = current.as_deref()
        {
            let labels = saved_account_labels("openai");
            let pool = crate::auth::account_pool::AccountPool::load();
            let current_key = crate::auth::account_pool::account_key("openai", Some(current));
            if labels.iter().any(|label| label == current)
                && !pool.excluded.contains(&current_key)
                && pool.is_member(&current_key, true)
            {
                let model = self.model();
                for label in labels.iter().filter(|label| label.as_str() != current) {
                    let key = crate::auth::account_pool::account_key("openai", Some(label));
                    if !pool.excluded.contains(&key)
                        && pool.is_member(&key, true)
                        && models::is_agent_model_for_failover(&model, "openai")
                        && saved_account_can_serve_model("openai", label, &model)
                        && (account_exhausted(AccountProviderKind::OpenAi, label).is_some()
                            || models::provider_unavailability_detail_for_account_label(
                                "openai",
                                Some(label),
                            )
                            .is_some())
                    {
                        // Usage-only revalidation may clear an early-reset mark.
                        // Never select a runtime or issue an alternate completion
                        // until the caller accepts the exact target prompt below.
                        crate::usage::revalidate_openai_account_exhaustion(label).await;
                    }
                }
            }
        }
        let exhausted_reason = account_kind(provider).and_then(|kind| {
            let labels: Vec<_> = stored_accounts(kind)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
            (!labels.is_empty()
                && labels
                    .iter()
                    .all(|label| account_exhausted(kind, label).is_some()))
            .then(|| account_failover::all_accounts_exhausted_reason(kind, &labels))
        });
        let initial_reason = exhausted_reason.as_deref().unwrap_or(initial_reason);
        if let Some(prompt) = current.as_deref().and_then(|current| {
            self.account_failover_prompt(provider, current, initial_reason, messages, tools, mode)
        }) {
            // No alternate request, runtime mutation or global override before
            // the caller's cancellable countdown has accepted this exact route.
            return Err(anyhow!(prompt.to_error_message()));
        }
        if let Some(current) = self.selected_account_for_provider(provider) {
            let key = Self::provider_key(provider);
            let pool = crate::auth::account_pool::AccountPool::load();
            if saved_account_labels(key).contains(&current)
                && pool.is_member(
                    &crate::auth::account_pool::account_key(key, Some(&current)),
                    true,
                )
            {
                let (chars, tokens) = Self::estimate_request_input(messages, tools, mode);
                for target in Self::fallback_sequence(provider)
                    .into_iter()
                    .filter(|target| *target != provider)
                {
                    if let Some(prompt) = self.cross_provider_pool_prompt(
                        provider,
                        target,
                        initial_reason.to_owned(),
                        chars,
                        tokens,
                    ) {
                        return Err(anyhow!(prompt.to_error_message()));
                    }
                }
            }
        }
        if let Some(reason) = exhausted_reason {
            return Err(anyhow!(reason));
        }
        Ok(None)
    }

    fn account_failover_prompt(
        &self,
        provider: ActiveProvider,
        current: &str,
        reason: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        mode: CompletionMode<'_>,
    ) -> Option<ProviderFailoverPrompt> {
        let key = Self::provider_key(provider);
        let labels = saved_account_labels(key);
        // Missing pins cannot heal to a different account. Neither may an
        // explicitly manual account silently enroll itself in the pool.
        let pool = crate::auth::account_pool::AccountPool::load();
        if !labels.iter().any(|label| label == current)
            || !pool.is_member(
                &crate::auth::account_pool::account_key(key, Some(current)),
                true,
            )
        {
            return None;
        }
        let (chars, tokens) = Self::estimate_request_input(messages, tools, mode);
        self.cross_provider_pool_prompt(provider, provider, reason.to_owned(), chars, tokens)
    }
}
