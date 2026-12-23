// Purpose: Validate failover routes, persist successful switches and expose model command helpers.
// Invariants: Recheck pool eligibility before switching and reset route-specific session state on success.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/types.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_messages.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
#[path = "model_context_commands.rs"]
mod model_commands;
pub(super) use model_commands::*;
#[path = "model_context_failover_notices.rs"]
mod failover_notices;
#[path = "model_context_fallback_recovery.rs"]
mod fallback_recovery;

use super::*;

#[path = "model_context_messages.rs"]
mod messages;
pub(super) use messages::*;
#[path = "model_context_budget.rs"]
mod budget;
#[path = "model_context_compaction_retry.rs"]
mod compaction_retry;
#[path = "model_context_countdown.rs"]
mod countdown;
#[path = "model_context_offers.rs"]
mod offers;
#[path = "model_context_recovery_log.rs"]
mod recovery_log;
#[path = "model_context_switching.rs"]
mod switching;
#[path = "model_context_turn_error.rs"]
mod turn_error;
#[path = "model_context_usage_cards.rs"]
mod usage_cards;

// Older daemons append transport details, including private session URLs.
// Match only result transport failures, not uncertain tool receipts.
fn hosted_result_unconfirmed(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    !lower.contains("tool outcome unknown")
        && lower
            .split_once(crate::network_retry::HostedTurnStop::Unknown.marker())
            .is_some_and(|(_, detail)| {
                let detail = detail.trim_start();
                detail.starts_with("could not verify original turn result")
                    || detail.starts_with("turn stream interrupted")
                    || detail.starts_with("turn stream ended without a result")
            })
}

impl App {
    /// Keep the actionable cause visible without dumping nested transport errors
    /// or repeated request/configuration advice into the transcript.
    pub(super) fn compact_provider_failure(reason: &str) -> String {
        if hosted_result_unconfirmed(reason) {
            return "Could not confirm the hosted turn’s result. It may still be running or already finished. Check the session before resending. Jcode did not resend your prompt.".into();
        }
        let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        let compact = reason.find('{').and_then(|start| {
            let mut values = serde_json::Deserializer::from_str(&reason[start..])
                .into_iter::<serde_json::Value>();
            let value = match values.next()? {
                Ok(value) => value,
                Err(error) => {
                    crate::logging::debug(&format!("Provider failure body is not JSON: {error}"));
                    return None;
                }
            };
            let message = value
                .pointer("/error/message")
                .or_else(|| value.get("message"))
                .and_then(serde_json::Value::as_str)?;
            Some(format!("{}{}", &reason[..start], message))
        });
        crate::util::truncate_str(compact.as_deref().unwrap_or(&reason), 240).to_string()
    }

    /// Reset route/session state and persist a successful local switch.
    /// `model_request` preserves an explicit provider prefix; for provider-only
    /// switches, pass the active model name. Returns the active model.
    pub(super) fn finalize_model_switch(&mut self, model_request: &str) -> String {
        self.claude_cli_controls.revision = self.claude_cli_controls.revision.wrapping_add(1);
        self.usage_reset.openai_quota_rejected = false;
        self.provider_session_id = None;
        self.session.provider_session_id = None;
        self.upstream_provider = None;
        self.serving_route = None;
        self.status_detail = None;
        self.invalidate_model_picker_cache();
        let active_model = self.provider.model();
        self.update_context_limit_for_model(&active_model, None);
        self.session
            .record_model_switch(self.provider.as_ref(), model_request);
        if let Some(kind) = jcode_provider_core::AccountProviderKind::from_key(self.provider.name())
            && let Some(pin) = self.provider.account_pin(kind)
        {
            self.session
                .account_pins
                .insert(kind.key().to_string(), pin);
        }
        self.session.model = Some(active_model.clone());
        if let Err(error) = self.session.save() {
            self.push_display_message(DisplayMessage::error(format!(
                "Model switched for this session, but the saved route could not be persisted: {error}"
            )));
        }
        active_model
    }

    fn apply_provider_switch_for_failover(
        &mut self,
        prompt: &crate::provider::ProviderFailoverPrompt,
    ) -> anyhow::Result<String> {
        // Out-of-credit failover between OpenAI-compatible profiles offers an
        // exact sibling model spec (`<profile>:<model>`) serving the same model.
        if Self::is_profile_failover_prompt(prompt) {
            self.provider.set_model(&prompt.to_provider)?;
            let active_model = self.provider.model();
            return Ok(self.finalize_model_switch(&active_model));
        }
        // Pool edits during the countdown apply to both ends. Derive the
        // source from the live provider, never stale prompt/session metadata.
        let provider = self.provider.name().to_ascii_lowercase();
        let provider = match provider.as_str() {
            "anthropic" | "claude" => "claude",
            "openai" => "openai",
            "copilot" | "gemini" | "cursor" | "antigravity" | "bedrock" | "openrouter" => {
                provider.as_str()
            }
            _ => anyhow::bail!("Source identity is unknown. Use /model to switch manually."),
        };
        let credential = self.provider.active_resolved_credential();
        let source_key = match (provider, credential) {
            ("claude" | "openai", Some(jcode_provider_core::ResolvedCredential::Oauth)) => {
                // An explicit saved-account route, else the account this
                // window resolved to (its pin or the default login).
                let kind = if provider == "openai" {
                    crate::provider::AccountProviderKind::OpenAi
                } else {
                    crate::provider::AccountProviderKind::Claude
                };
                let label = self
                    .provider
                    .oauth_account_label()
                    .or_else(|| self.provider.resolved_account_label(kind))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Source account identity is unknown. Use /model to switch manually."
                        )
                    })?;
                let exists = if provider == "openai" {
                    crate::auth::codex::list_accounts()
                        .unwrap_or_default()
                        .iter()
                        .any(|account| account.label == label)
                } else {
                    crate::auth::claude::list_accounts()
                        .unwrap_or_default()
                        .iter()
                        .any(|account| account.label == label)
                };
                anyhow::ensure!(
                    exists,
                    "Source account no longer exists. Use /model to switch manually."
                );
                crate::auth::account_pool::account_key(provider, Some(&label))
            }
            ("claude", Some(jcode_provider_core::ResolvedCredential::ApiKey)) => {
                "anthropic-api".to_string()
            }
            ("openai", Some(jcode_provider_core::ResolvedCredential::ApiKey)) => {
                "openai-api".to_string()
            }
            ("claude" | "openai", _) => {
                anyhow::bail!("Source credential is unknown. Use /model to switch manually.")
            }
            _ => provider.to_string(),
        };
        let api_key = source_key.ends_with("-api")
            || credential == Some(jcode_provider_core::ResolvedCredential::ApiKey)
            || crate::provider_catalog::login_providers()
                .iter()
                .any(|login| {
                    login.id == source_key
                        && login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey
                });
        let pool = crate::auth::account_pool::AccountPool::load();
        anyhow::ensure!(
            !pool.excluded.contains(&source_key)
                && pool.is_member(
                    &source_key,
                    crate::auth::account_pool::default_member(&source_key, api_key)
                ),
            "Source is no longer in the auto-switch pool. Use /model to switch manually."
        );
        let route = prompt.target_route.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "No pool-approved target route was supplied. Use /model to switch manually."
            )
        })?;
        anyhow::ensure!(
            crate::provider::MultiProvider::is_failover_route_pool_approved(route),
            "Target is no longer in the auto-switch pool. Use /model to switch manually."
        );
        self.provider.set_model(route)?;
        Ok(self.finalize_model_switch(route))
    }

    /// Out-of-credit failover between OpenAI-compatible profiles names an
    /// exact `<profile>:<model>` target; built-in provider and saved-account
    /// prompts name a provider and carry a pool-approved `target_route`.
    pub(super) fn is_profile_failover_prompt(
        prompt: &crate::provider::ProviderFailoverPrompt,
    ) -> bool {
        prompt.to_provider.contains(':')
    }

    /// The model routes to consider when computing an error fallback, working in
    /// both local and remote sessions. Mirrors the model-picker's route source so
    /// the offered fallback matches what `/model` would show.
    fn fallback_candidate_routes(&self) -> Vec<crate::provider::ModelRoute> {
        if self.is_remote {
            if !self.remote_model_options.is_empty() {
                self.remote_model_options.clone()
            } else {
                self.build_remote_model_routes_fallback()
            }
        } else {
            self.provider.model_routes()
        }
    }

    pub(super) fn current_provider_label_for_fallback(&self) -> String {
        if self.is_remote {
            self.remote_provider_name
                .clone()
                .unwrap_or_else(|| "remote".to_string())
        } else {
            self.provider.name().to_string()
        }
    }

    fn current_model_for_fallback(&self) -> String {
        if self.is_remote {
            self.remote_provider_model
                .clone()
                .unwrap_or_else(|| self.provider.model())
        } else {
            self.provider.model()
        }
    }

    /// Short label for a route, e.g. "claude-sonnet-4 via OAuth (Anthropic)".
    fn describe_route(route: &crate::provider::ModelRoute) -> String {
        let method = crate::provider::ModelRouteApiMethod::parse(&route.api_method).display_label();
        format!("{} via {} ({})", route.model, method, route.provider)
    }

    /// The pool identity is independent of model availability. A failed source
    /// may be cooling down, but its explicit membership still governs consent.
    fn fallback_pool_identity(api_method: &str, provider: &str) -> Option<(String, bool)> {
        let key = jcode_provider_core::route_pool_key_for_provider(api_method, provider)?;
        let api_key = if key.ends_with("-api") {
            true
        } else if key.contains(':') || key == crate::auth::account_pool::JCODE_SUBSCRIPTION_KEY {
            false
        } else {
            crate::provider_catalog::login_providers()
                .iter()
                .find(|login| login.id == key)
                .map(|login| {
                    login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey
                })
                .unwrap_or(true)
        };
        Some((key, api_key))
    }
}

include!("model_context_helpers_01.rs");
