//! A named relay route may be an automatic pool source or an exact user pin.
use super::Session;
use crate::provider::Provider;
use anyhow::{Result, ensure};

impl Session {
    /// Recover a saved named route before model defaults or credential healing.
    /// A removed profile must not become an unqualified model request.
    pub fn needs_gateway_check(&self) -> bool {
        let config = crate::config::config();
        let key = self.provider_key.as_deref();
        self.gateway_binding.is_some()
            || self
                .route_api_method
                .as_deref()
                .is_some_and(|s| s.starts_with("openai-compatible:"))
            || self
                .model
                .as_deref()
                .and_then(|m| m.split_once(':'))
                .is_some_and(|(p, _)| config.providers.contains_key(p))
            || key.is_some_and(|k| {
                config.providers.contains_key(k)
                    || k.starts_with("openai-compatible:")
                    || (!self.externally_stored
                        && !self.has_serverless_route()
                        && !matches!(k, "serverless" | "acp" | "auto" | "unknown" | "jcode")
                        // A provider with its own runtime key has no gateway
                        // alias. Named transports have Claude/OpenRouter here.
                        && !self.env_snapshots.last().is_some_and(|s|s.provider.eq_ignore_ascii_case(k))
                        && jcode_provider_core::oauth_account_label(k).is_none()
                        && !k.starts_with("claude-code:")
                        && jcode_provider_core::parse_provider_hint(k).is_none()
                        && jcode_provider_core::AuthRoute::parse(k).is_none()
                        && jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(k)
                            .is_none())
            })
    }

    pub fn restore_gateway(&self, runtime: &dyn Provider) -> Result<()> {
        let error = || {
            anyhow::anyhow!(
                "Cannot verify the saved gateway transport and endpoint. Use jcode session reselect on the inactive session."
            )
        };
        let key = self.provider_key.as_deref().ok_or_else(error)?;
        let name = key.strip_prefix("openai-compatible:").unwrap_or(key);
        let model = self
            .model
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(error)?;
        // Session.model is the runtime ID. A matching leading component is literal.
        // A fork can lack environment snapshots. An independent native
        // provider can attest its own key, never a named gateway route.
        if self.gateway_binding.is_none()
            && self.route_api_method.is_none()
            && key == runtime.name()
            && !crate::config::config().providers.contains_key(key)
            && runtime.gateway_binding().is_none()
            && runtime.config_profile().is_none()
        {
            if runtime.model() != model {
                runtime.set_model(model)?;
                ensure!(runtime.model() == model, "Cannot restore the saved model");
            }
            return Ok(());
        }
        let expected = self.gateway_binding.as_deref().ok_or_else(error)?;
        let configured = crate::config::config()
            .providers
            .get(name)
            .and_then(crate::provider_catalog::configured_gateway_binding);
        if configured.as_deref() != Some(expected) {
            return Err(error());
        }
        runtime
            .set_model(&format!("{name}:{model}"))
            .map_err(|_| error())?;
        if runtime.config_profile().as_deref() != Some(name)
            || runtime.gateway_binding().as_deref() != Some(expected)
            || runtime.model() != model
            || self.route_api_method.as_deref().is_some_and(|method| {
                method != key
                    && method.strip_prefix("openai-compatible:") != Some(name)
                    && runtime.active_route_api_method().as_deref() != Some(method)
            })
        {
            return Err(error());
        }
        Ok(())
    }

    /// A preview has no side effects on the session. Both invocations select
    /// through the ordinary runtime and prove the same destination and revision.
    pub fn reselect_gateway(id: &str, choice: &str, confirm: Option<&str>) -> Result<String> {
        use sha2::{Digest, Sha256};
        let _owner = Self::lock_execution(id)?;
        let mut session = Self::load_for_execution(id)?;
        ensure!(
            session.needs_gateway_check() && !session.has_serverless_route(),
            "Expected an inactive local gateway session"
        );
        let (name, model) = choice
            .split_once(':')
            .filter(|(p, m)| !p.is_empty() && !m.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Choose a profile:model"))?;
        let config = crate::config::Config::load_strict()?;
        let profile = config
            .providers
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("Unknown gateway profile"))?;
        let binding = crate::provider_catalog::configured_gateway_binding(profile)
            .ok_or_else(|| anyhow::anyhow!("Cannot verify gateway destination"))?;
        let runtime = crate::provider::MultiProvider::new_fast();
        session.model = Some(model.to_owned());
        session.provider_key = Some(name.to_owned());
        session.route_api_method = None;
        session.gateway_binding = Some(binding.clone());
        session.restore_gateway(&runtime)?;
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&(id, choice, &binding))?);
        for path in [super::session_path(id)?, super::session_journal_path(id)?] {
            if path.try_exists()? {
                hash.update(Sha256::digest(std::fs::read(path)?));
            }
        }
        let revision = format!("{:x}", hash.finalize());
        let Some(confirm) = confirm else {
            return Ok(format!(
                "Session {id}, {choice}, {:?}, destination {binding}. Check your profile address and repeat with --confirm {revision}",
                profile.provider_type
            ));
        };
        ensure!(
            confirm == revision,
            "Session or gateway has changed. Preview the selection again."
        );
        session.provider_session_id = None;
        session.capture_route(&runtime);
        session.record_model_switch(&runtime, choice);
        session.restore_gateway(&runtime)?;
        ensure!(
            matches!(session.save_delivery()?, super::SaveOutcome::Written { .. }),
            "Session was not saved"
        );
        session.sync_saved()?;
        Ok(format!("Saved {choice} for {id}"))
    }

    pub fn capture_route(&mut self, provider: &dyn Provider) {
        self.route_api_method = provider.active_route_api_method();
        self.gateway_binding = provider.gateway_binding();
        self.allow_account_failover = provider.automatic_account_failover();
        self.allow_model_fallback = provider.automatic_model_fallback();
    }

    /// Pinning even the same account revokes its automatic selection policy.
    pub fn pin_route(&mut self, method: String) {
        self.route_api_method = Some(method);
        self.allow_account_failover = false;
        self.allow_model_fallback = false;
    }

    /// Copy route identity and selection intent together. Even an automatic
    /// route has an account label, so copying just the label creates a pin.
    pub fn inherit_provider_route(&mut self, parent: &Self) {
        self.provider_key.clone_from(&parent.provider_key);
        self.route_api_method.clone_from(&parent.route_api_method);
        self.gateway_binding.clone_from(&parent.gateway_binding);
        self.allow_account_failover = parent.allow_account_failover;
        self.allow_model_fallback = parent.allow_model_fallback;
    }

    pub fn initialize_provider(&mut self, provider: &dyn Provider) {
        if self.model.is_none() {
            self.model = Some(provider.model());
            if self.route_api_method.is_none() {
                self.capture_route(provider);
            }
        }
        if self.provider_key.is_none() {
            self.provider_key = super::derive_session_provider_key(provider.name());
        }
    }

    /// A method belongs to one transport. A gateway may have no method of its own.
    pub fn record_model_provider(&mut self, provider: &dyn Provider, request: &str) {
        self.gateway_binding = provider.gateway_binding();
        let key = crate::provider::MultiProvider::session_provider_key_after_model_switch(
            request,
            provider.name(),
            self.provider_key.as_deref(),
        );
        if self.provider_key != key {
            self.route_api_method = None;
            self.provider_key = key;
        }
    }

    /// A bare provider switch on the relay explicitly clears any previous
    /// credential, including API keys. Other providers may not expose a method.
    pub fn record_model_switch(&mut self, provider: &dyn Provider, request: &str) {
        self.record_model_provider(provider, request);
        if provider.name() == "serverless" {
            self.capture_route(provider);
            // The generic model-key parser canonicalizes `openai:` to OAuth.
            // An unqualified gateway route deliberately pinpoints neither credential.
            if self.route_api_method.is_none()
                && let Some((prefix, _)) = request.split_once(':')
                && let Some(route) = jcode_provider_core::AuthRoute::parse(prefix)
            {
                self.provider_key = Some(route.provider.bare_model_prefix().into());
            }
            return;
        }
        self.allow_account_failover = false;
        self.allow_model_fallback = false;
        if provider.name().eq_ignore_ascii_case("antigravity") {
            self.route_api_method = Some("acp".into());
        } else if let Some(method) = provider.active_route_api_method() {
            self.route_api_method = Some(method);
        } else if let Some(label) = provider.oauth_account_label() {
            let method = if provider.name().eq_ignore_ascii_case("openai") {
                "openai-oauth"
            } else {
                "claude-oauth"
            };
            self.route_api_method = Some(format!("{method}@{label}"));
        } else if self
            .route_api_method
            .as_deref()
            .is_some_and(|method| jcode_provider_core::oauth_account_label(method).is_some())
        {
            self.route_api_method = None;
        }
    }

    /// Explicit opt-in for legacy sessions. This is not a model selection or
    /// login attempt: never refresh credentials, change the model or edit the pool.
    pub fn enable_account_failover(&mut self, provider: &dyn Provider) -> Result<()> {
        use crate::auth::account_pool::{AccountPool, default_member};
        ensure!(
            crate::config::Config::load()
                .provider
                .same_provider_account_failover,
            "Same-provider account failover is disabled in settings"
        );
        let method = self
            .route_api_method
            .as_deref()
            .or(self.provider_key.as_deref())
            .filter(|method| jcode_provider_core::oauth_account_label(method).is_some())
            .ok_or_else(|| {
                anyhow::anyhow!("Select a named serverless OAuth account with /model first")
            })?
            .to_owned();
        let key = jcode_provider_core::route_pool_key(&method)
            .ok_or_else(|| anyhow::anyhow!("Unknown account route"))?;
        ensure!(
            AccountPool::load().is_member(&key, default_member(&key, false)),
            "The selected account is outside the auto-switch pool. Check /account first."
        );
        let model = self
            .model
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Select a serverless model with /model first"))?;
        let was_automatic = provider.automatic_account_failover();
        ensure!(
            provider.set_account_failover_for(&model, &method, true),
            "Select the saved model and account on the serverless gateway with /model first"
        );
        let old = self.route_api_method.replace(method.clone());
        let previous = std::mem::replace(&mut self.allow_account_failover, true);
        if let Err(error) = self.save_prepared() {
            provider.set_account_failover_for(&model, &method, was_automatic);
            self.route_api_method = old;
            self.allow_account_failover = previous;
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test]
async fn stale_save_cannot_undo_a_terminal_boundary() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut session = Session::create(None, None);
    let msg = crate::message::Message::user("kept");
    let id = session.add_message(msg.role, msg.content);
    session.save_prepared().unwrap();
    let mut stale = Session::load_for_execution(&session.id).unwrap();
    session.commit_input_boundary().unwrap();
    assert!(stale.save_prepared().is_err());
    assert_eq!(
        Session::load(&session.id).unwrap().retained_through,
        Some(id)
    );
}
