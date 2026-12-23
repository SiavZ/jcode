// Purpose: Apply startup account pins and reconcile completed Claude logins with the live provider.
// Invariants: Reapply pins after model selection and propagate failures for the active account family.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/startup_accounts.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/startup_accounts.rs
// └── crates/jcode-app-core/src/agent.rs
use super::*;
use crate::provider::{AccountPin, AccountProviderKind as Kind};
use jcode_provider_core::CredentialMode;
use std::collections::BTreeMap;

fn family(provider: &dyn Provider) -> Option<Kind> {
    Kind::from_key(provider.name()).or_else(|| {
        matches!(provider.name(), "Claude Code" | "ClaudeCode").then_some(Kind::ClaudeCode)
    })
}

fn select(
    provider: &dyn Provider,
    pins: &BTreeMap<String, AccountPin>,
    model: Option<&str>,
) -> Result<()> {
    let active = family(provider);
    let current_model = provider.model();
    for (key, pin) in pins {
        let kind = Kind::from_key(key).ok_or_else(|| anyhow::anyhow!("Unknown account family"))?;
        if let Err(error) = provider.set_account_pin(kind, Some(pin.clone())) {
            if active == Some(kind) {
                return Err(error);
            }
            // An unavailable inactive runtime keeps its saved proof for later selection.
            logging::debug(&format!(
                "Startup {key} account is retained without a runtime: {error:#}"
            ));
        }
    }
    if let Some(model) = model.or_else(|| {
        (active.is_some_and(|kind| pins.contains_key(kind.key()))
            && provider.credential_mode() != CredentialMode::ApiKey)
            .then_some(current_model.as_str())
    }) {
        crate::provider::startup_account_pins::apply_model(provider, model, pins)?;
    }
    // Generic model routes may clear a pin while selecting their runtime.
    for (key, pin) in pins {
        let kind = Kind::from_key(key).ok_or_else(|| anyhow::anyhow!("Unknown account family"))?;
        if provider.account_pin(kind).as_ref() != Some(pin)
            && let Err(error) = provider.set_account_pin(kind, Some(pin.clone()))
            && family(provider) == Some(kind)
        {
            return Err(error);
        }
    }
    Ok(())
}

impl Agent {
    pub fn apply_startup_account_pins(
        &mut self,
        requested: &BTreeMap<String, AccountPin>,
        model: Option<&str>,
    ) -> Result<()> {
        let mut pins = crate::auth::account_selectors::normalize(requested)?;
        let model = model
            .map(|model| crate::auth::account_selectors::capture_model(model, &mut pins))
            .transpose()?;
        // Capability checks run against an independent fork before this window changes.
        select(self.provider.fork().as_ref(), &pins, model.as_deref())?;
        let previous = self.session.clone();
        let previous_mode = self.provider.credential_mode();
        let previous_model = self.provider_model();
        let previous_family = family(self.provider.as_ref());
        let previous_active_pin = previous_family.and_then(|kind| self.provider.account_pin(kind));
        let previous_pins: Vec<_> = Kind::ALL
            .into_iter()
            .map(|kind| {
                (
                    kind,
                    self.provider.account_pin(kind),
                    self.provider.account_failover_home(kind),
                )
            })
            .collect();
        let result = (|| {
            select(self.provider.as_ref(), &pins, model.as_deref())?;
            let pins = crate::auth::account_selectors::normalize(&pins)?;
            for (key, pin) in pins {
                let kind = Kind::from_key(&key)
                    .ok_or_else(|| anyhow::anyhow!("Unknown account family"))?;
                self.provider.set_account_failover_home(kind, None);
                self.session.account_failover_home.remove(&key);
                self.session.account_pins.insert(key, pin);
            }
            if let Some(model) = &model {
                self.session.provider_key =
                    crate::provider::MultiProvider::session_provider_key_after_model_switch(
                        model,
                        self.provider.name(),
                        previous.provider_key.as_deref(),
                    );
            }
            let active = family(self.provider.as_ref());
            if previous_family != active {
                self.session.provider_key = self.provider_key_for_new_session();
                self.session.route_api_method = None;
            }
            if active == Some(Kind::ClaudeCode)
                && let Some(pin) = self.provider.account_pin(Kind::ClaudeCode)
            {
                let route = jcode_provider_core::claude_code_api_method(Some(&pin.label));
                self.session.route_api_method = Some(route.clone());
                self.session.provider_key = Some(route);
                self.session.account_pins.insert("claude-code".into(), pin);
                self.provider
                    .set_account_failover_home(Kind::ClaudeCode, None);
                self.session.account_failover_home.remove("claude-code");
            }
            if let Some((method, label)) = self.observed_oauth_account_route() {
                self.session.route_api_method = Some(format!("{method}@{label}"));
                self.session.provider_key = Some(method.into());
            } else if model.is_some()
                && self
                    .session
                    .route_api_method
                    .as_deref()
                    .is_some_and(|route| jcode_provider_core::oauth_account_label(route).is_some())
            {
                self.session.route_api_method = None;
            }
            self.session.model = Some(self.provider_model());
            let reset = previous_family != active
                || previous_model != self.provider_model()
                || previous_mode != self.provider.credential_mode()
                || previous_active_pin != active.and_then(|kind| self.provider.account_pin(kind));
            if reset {
                self.session.provider_session_id = None;
            }
            self.session.save_prepared()?;
            Ok(reset)
        })();
        let reset = match result {
            Ok(reset) => reset,
            Err(error) => {
                let route = previous
                    .route_api_method
                    .as_deref()
                    .or(previous.provider_key.as_deref());
                let model = route
                    .map(|route| format!("{route}:{previous_model}"))
                    .unwrap_or(previous_model);
                if let Err(restore) = self.provider.set_model(&model) {
                    logging::error(&format!(
                        "Could not restore startup model after failure: {restore:#}"
                    ));
                }
                if let Err(restore) = self.provider.set_credential_mode(previous_mode) {
                    logging::error(&format!(
                        "Could not restore startup credential mode: {restore:#}"
                    ));
                }
                for (kind, pin, home) in previous_pins {
                    if let Err(restore) = self.provider.set_account_pin(kind, pin) {
                        logging::error(&format!(
                            "Could not restore startup account after failure: {restore:#}"
                        ));
                    }
                    self.provider.set_account_failover_home(kind, home);
                }
                self.session = previous;
                return Err(error);
            }
        };
        if reset {
            self.provider_session_id = None;
            self.provider_conversation_reset_pending = true;
        }
        self.record_observed_account_pins();
        self.provider_runtime_state
            .apply(crate::provider::ProviderStateEvent::UserSelectedModel {
                model: self.provider.model(),
            });
        self.refresh_compaction_budget();
        self.turn_ownership.observer().record_user_choice();
        Ok(())
    }

    pub(crate) fn apply_completed_claude_login(&mut self, label: Option<&str>) -> Result<()> {
        anyhow::ensure!(
            family(self.provider.as_ref()) == Some(Kind::Claude)
                && self.provider.credential_mode() != CredentialMode::ApiKey,
            "Claude login no longer owns this window route"
        );
        if let Some(label) = label {
            let pin = crate::auth::account_pins::claude_pin(label)?;
            return self
                .apply_startup_account_pins(&BTreeMap::from([("claude".into(), pin)]), None);
        }
        let previous = self.session.clone();
        let pin = self.provider.account_pin(Kind::Claude);
        let home = self.provider.account_failover_home(Kind::Claude);
        let mode = self.provider.credential_mode();
        let result = (|| {
            self.provider.set_account_pin(Kind::Claude, None)?;
            self.provider.set_credential_mode(CredentialMode::OAuth)?;
            self.provider.reload_credentials();
            self.session.account_pins.remove("claude");
            self.session.account_failover_home.remove("claude");
            self.provider.set_account_failover_home(Kind::Claude, None);
            self.session.route_api_method = Some("claude-oauth".into());
            self.session.provider_key = Some("claude-oauth".into());
            self.session.provider_session_id = None;
            self.session.save_prepared()
        })();
        if let Err(error) = result {
            if let Err(restore) = self.provider.set_account_pin(Kind::Claude, pin) {
                logging::error(&format!(
                    "Could not restore account after login failure: {restore:#}"
                ));
            }
            if let Err(restore) = self.provider.set_credential_mode(mode) {
                logging::error(&format!(
                    "Could not restore mode after login failure: {restore:#}"
                ));
            }
            self.provider.set_account_failover_home(Kind::Claude, home);
            self.provider.reload_credentials();
            self.session = previous;
            return Err(error);
        }
        self.provider_session_id = None;
        self.provider_conversation_reset_pending = true;
        self.record_observed_account_pins();
        self.turn_ownership.observer().record_user_choice();
        Ok(())
    }
}
