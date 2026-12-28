// Purpose: Mirror saved-account pins between session and provider, restore pins on resume, record failover and failed routes, and expose pin and inheritance accessors.
// Invariants: Pins naming removed or relabelled accounts are dropped with a notice, and a user choice clears the failover home without touching other sessions.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

impl Agent {
    /// A retained saved-account pin is not evidence that requests use OAuth.
    /// Explicit API-key routes keep their pin for later subscription selection.
    pub(in crate::agent) fn observed_oauth_account_route(&self) -> Option<(&'static str, String)> {
        if self.provider.active_resolved_credential()
            != Some(jcode_provider_core::ResolvedCredential::Oauth)
        {
            return None;
        }
        let method = match self.provider.name().to_ascii_lowercase().as_str() {
            "openai" => "openai-oauth",
            "claude" | "anthropic" => "claude-oauth",
            _ => return None,
        };
        Some((method, self.provider.oauth_account_label()?))
    }

    pub(in crate::agent) fn sync_cli_route(&mut self) -> bool {
        let kind = crate::provider::AccountProviderKind::ClaudeCode;
        let pin = self.provider.account_pin(kind);
        let route =
            jcode_provider_core::claude_code_api_method(pin.as_ref().map(|p| p.label.as_str()));
        // A worker records the resolved default instance as its method.
        // Keep that evidence without turning the default into a pinned login.
        let method = self.session.route_api_method.as_deref();
        let confirmed = method == Some(&route)
            || pin.is_none()
                && method.is_some_and(|m| {
                    m.strip_prefix("claude-code:").is_some_and(|label| {
                        self.provider.resolved_account_label(kind).as_deref() == Some(label)
                    })
                });
        if self.session.provider_key.as_ref() == Some(&route)
            && confirmed
            && self.session.account_pins.get(kind.key()) == pin.as_ref()
        {
            return false;
        }
        if let Some(pin) = pin {
            self.session.account_pins.insert(kind.key().into(), pin);
        } else {
            self.session.account_pins.remove(kind.key());
        }
        self.session.provider_key = Some(route.clone());
        self.session.route_api_method = Some(route);
        self.session.model = Some(self.provider_model());
        true
    }

    /// Mirror an explicit saved-account binding into the persisted route so
    /// resume and swarm children restore the same login. The binding is the
    /// window's account pin, which `/accounts switch`, failover and return home
    /// may move, so the route follows it instead of refusing the change.
    pub(in crate::agent) fn sync_bound_account_route(&mut self) {
        if self.provider.name() == "serverless" {
            return; // The gateway owns route identity; missing host OAuth state proves no account change.
        }
        if self.on_claude_code() {
            if self.sync_cli_route() {
                self.persist_session_best_effort("observed Claude Code account");
            }
            return;
        }
        let Some((method, label)) = self.observed_oauth_account_route() else {
            if self
                .session
                .route_api_method
                .as_deref()
                .and_then(jcode_provider_core::oauth_account_label)
                .is_some()
            {
                // The window no longer has an explicit binding (unpinned, or
                // moved to an API key): keep the stale label from blocking it.
                self.session.route_api_method = None;
                self.persist_session_best_effort("cleared saved account route");
            }
            return;
        };
        let route = format!("{method}@{label}");
        let pin_label_changed = crate::session_accounts::sync_bound_account_pin_label(
            &mut self.session,
            method,
            &label,
        );
        if self.session.route_api_method.as_deref() == Some(route.as_str()) {
            if pin_label_changed {
                self.persist_session_best_effort("observed saved account label");
            }
            return;
        }
        self.session.route_api_method = Some(route);
        self.session.provider_key = Some(method.to_string());
        self.session.model = Some(self.provider_model());
        self.persist_session_best_effort("observed saved account route");
    }

    /// A model or route change can select a saved account (`claude-oauth@label`
    /// routes) or drop one (generic routes). That is a user choice: record it
    /// like `/accounts switch`, so the next stream does not report it as a
    /// failover move.
    pub(in crate::agent) fn adopt_provider_account_pins(&mut self) {
        for kind in crate::provider::AccountProviderKind::ALL {
            let provider_pin = self.provider.account_pin(kind);
            if self.observed_account_pins.get(&kind).cloned().flatten() == provider_pin {
                continue;
            }
            let key = kind.key().to_string();
            let reason = match &provider_pin {
                Some(pin) => format!("this window now uses {}", pin.label),
                None => "this window follows the default account".to_string(),
            };
            match provider_pin {
                Some(pin) => {
                    self.session.account_pins.insert(key.clone(), pin);
                }
                None => {
                    self.session.account_pins.remove(&key);
                }
            }
            self.pending_account_notices.push((kind, reason));
            self.provider.set_account_failover_home(kind, None);
            self.session.account_failover_home.remove(&key);
        }
        self.record_observed_account_pins();
    }

    pub(in crate::agent) fn record_failed_account_route(&mut self, error: &str) {
        // Tenant account health is stored by the gateway's vault router. Its
        // account labels and provider names need not be unique on this host.
        if crate::tool::remote_exec::reserved_worker_scope(&self.session.id)
            || self.provider.owns_agent_loop()
            || crate::network_retry::hosted_turn_stop(error).is_some()
        {
            return;
        }
        self.sync_bound_account_route();
        if !jcode_provider_core::classify_failover_error_message(error)
            .should_mark_provider_unavailable()
        {
            return;
        }
        let provider = self.provider.name().to_ascii_lowercase();
        let provider = match provider.as_str() {
            "openai" => "openai",
            "claude" | "anthropic" => "claude",
            "antigravity" => "antigravity",
            "copilot" => "copilot",
            "gemini" => "gemini",
            "cursor" => "cursor",
            "bedrock" => "bedrock",
            "openrouter" => "openrouter",
            _ => return,
        };
        let label = self.provider.oauth_account_label();
        let slot = self.provider.display_name();
        let slot = crate::provider::models::openrouter_slot_cooldown_key(&slot);
        let profile = self.provider.config_profile();
        let claude_api = crate::provider::models::anthropic_api_cooldown_key(profile.as_deref());
        let (key, label) = match (
            provider,
            self.provider.active_resolved_credential(),
            label.as_deref(),
        ) {
            (
                "openai" | "claude",
                Some(jcode_provider_core::ResolvedCredential::Oauth),
                Some(label),
            ) => (provider, Some(label)),
            ("openai", Some(jcode_provider_core::ResolvedCredential::ApiKey), _) => {
                ("openai-api", None)
            }
            ("claude", Some(jcode_provider_core::ResolvedCredential::ApiKey), _) => {
                (claude_api.as_str(), None)
            }
            ("openai" | "claude", _, _) => return,
            ("openrouter", _, _) => (slot.as_str(), None),
            (single, _, _) => (single, None),
        };
        // Each rejection fences probes, including a rejection during an existing cooldown.
        crate::provider::record_provider_unavailable_for_account_label(key, label, error);
    }

    /// Push the session's per-provider account pins, failover toggle, and
    /// failover home onto the provider instance. Pins whose account no longer
    /// exists are dropped (the session falls back to the default account).
    /// Kinds without a pin are unpinned, since a restored session may reuse a
    /// provider instance that carried another session's pin.
    /// A saved Claude account runs through its Claude Code instance unless
    /// toggled native, so the session's Claude account selects that instance.
    fn claude_cli_pin_for_session(&self) -> Option<crate::provider::AccountPin> {
        use crate::provider::AccountProviderKind;
        let label = self
            .session
            .account_pins
            .get(AccountProviderKind::Claude.key())
            .and_then(|pin| crate::session_accounts::resolve_pin(AccountProviderKind::Claude, pin))
            .or_else(|| {
                let route = self.session.route_api_method.as_deref()?;
                route
                    .starts_with("claude-oauth@")
                    .then(|| jcode_provider_core::oauth_account_label(route))
                    .flatten()
                    .map(str::to_string)
            })?;
        let instance = crate::auth::claude_code::instance_for_account(&label)?;
        Some(crate::provider::AccountPin::new(instance, None))
    }

    pub fn restore_account_pins_from_session(&mut self) {
        use crate::provider::AccountProviderKind;
        let mut dropped = Vec::new();
        for kind in AccountProviderKind::ALL {
            let key = kind.key();
            let session_pin = self.session.account_pins.get(key).cloned().or_else(|| {
                (kind == AccountProviderKind::ClaudeCode)
                    .then(|| self.claude_cli_pin_for_session())
                    .flatten()
            });
            match session_pin {
                Some(pin) => match crate::session_accounts::resolve_pin(kind, &pin) {
                    Some(label) => {
                        let mut pin = pin;
                        pin.label = label;
                        if let Err(e) = self.provider.set_account_pin(kind, Some(pin.clone())) {
                            logging::warn(&format!(
                                "Failed to restore {key} account pin '{}': {e}",
                                pin.label
                            ));
                        } else {
                            self.session.account_pins.insert(key.to_string(), pin);
                        }
                    }
                    None if pin.record_id.is_some() => {
                        if let Err(error) = self.provider.set_account_pin(kind, Some(pin.clone())) {
                            logging::warn(&format!("Cannot restore {key} saved record: {error}"));
                        }
                        self.pending_account_notices.push((kind, format!(
                            "Saved account '{}' was removed or replaced; select an account again", pin.label
                        )));
                    }
                    None => {
                        let reason = crate::session_accounts::dropped_pin_reason(kind, &pin);
                        logging::warn(&format!(
                            "Session {} was pinned to {key} account '{}': {reason}",
                            self.session.id, pin.label
                        ));
                        // Never keep a pin whose label now names another
                        // login: unpin the provider too, so it cannot carry
                        // a stale pin from an earlier session.
                        if self.provider.account_pin(kind).is_some()
                            && let Err(error) = self.provider.set_account_pin(kind, None)
                        {
                            logging::warn(&format!("Could not clear {key} account pin: {error}"));
                        }
                        self.pending_account_notices.push((kind, reason));
                        dropped.push(key.to_string());
                    }
                },
                None => {
                    if self.provider.account_pin(kind).is_some()
                        && let Err(error) = self.provider.set_account_pin(kind, None)
                    {
                        logging::warn(&format!("Could not clear {key} account pin: {error}"));
                    }
                }
            }
            self.provider.set_account_failover_home(
                kind,
                self.session.account_failover_home.get(key).cloned(),
            );
        }
        for key in dropped {
            self.session.account_pins.remove(&key);
        }
        self.provider
            .set_account_failover(self.session.account_failover);
        self.record_observed_account_pins();
    }

    /// `SessionAccountChanged` events for pins that restore had to drop (the
    /// account was removed, or its label now names another login). Drained
    /// once, by whoever can reach the client first.
    pub fn take_account_notices(&mut self) -> Vec<ServerEvent> {
        std::mem::take(&mut self.pending_account_notices)
            .into_iter()
            .map(|(kind, what)| {
                let uses = crate::session_accounts::current_use_suffix_with_pins(
                    self.provider.as_ref(),
                    &self.session.account_pins,
                    kind,
                );
                crate::session_accounts::account_changed_event_with_pins(
                    self.provider.as_ref(),
                    &self.session.account_pins,
                    kind,
                    Some(format!("{what}{uses}")),
                )
            })
            .collect()
    }

    /// Remember what the provider reports now, so the next post-stream sync
    /// only reacts to moves the provider made on its own.
    pub(in crate::agent) fn record_observed_account_pins(&mut self) {
        for kind in crate::provider::AccountProviderKind::ALL {
            self.observed_account_pins
                .insert(kind, self.provider.account_pin(kind));
        }
    }

    /// Pin (or unpin with `None`) this session to one stored account. Only
    /// this session's provider instance changes; the stored default and other
    /// sessions are untouched. A user choice clears the failover home.
    pub fn set_account_pin(
        &mut self,
        kind: crate::provider::AccountProviderKind,
        pin: Option<crate::provider::AccountPin>,
    ) -> Result<()> {
        crate::session_accounts::apply_manual_pin(
            self.provider.as_ref(),
            &mut self.session,
            kind,
            pin,
        )?;
        self.provider_runtime_state
            .apply(crate::provider::ProviderStateEvent::UserSelectedModel {
                model: self.provider.model(),
            });
        self.record_observed_account_pins();
        self.sync_bound_account_route();
        self.turn_ownership.observer().record_user_choice();
        self.log_env_snapshot("set_account_pin");
        self.session.save_prepared()?;
        Ok(())
    }

    /// Conditionally migrate this session's pin and failover home from
    /// `expected` to `replacement` (see `session_accounts::migrate_pin_identity`).
    /// Returns whether anything changed. A non-matching session is a no-op, so
    /// a newer user choice or a failover move is never stomped.
    pub fn replace_account_pin_identity(
        &mut self,
        kind: crate::provider::AccountProviderKind,
        expected: &crate::provider::AccountPin,
        replacement: &crate::provider::AccountPin,
    ) -> Result<bool> {
        if expected == replacement {
            return Ok(false);
        }
        let changed = crate::session_accounts::migrate_pin_identity(
            self.provider.as_ref(),
            &mut self.session,
            kind,
            expected,
            replacement,
        )?;
        if changed {
            self.record_observed_account_pins();
            self.sync_bound_account_route();
            self.log_env_snapshot("replace_account_pin_identity");
            self.session.save()?;
        }
        Ok(changed)
    }

    /// Per-session same-provider account failover toggle (`None` = config).
    pub fn set_account_failover(&mut self, enabled: Option<bool>) -> Result<()> {
        self.provider.set_account_failover(enabled);
        self.session.account_failover = enabled;
        self.turn_ownership.observer().record_user_choice();
        self.log_env_snapshot("set_account_failover");
        self.session.save()?;
        Ok(())
    }

    pub fn account_pins(&self) -> &std::collections::BTreeMap<String, crate::provider::AccountPin> {
        &self.session.account_pins
    }

    pub fn account_failover(&self) -> Option<bool> {
        self.session.account_failover
    }

    /// Account state a child session inherits from this one.
    pub fn account_inheritance(&self) -> crate::session_accounts::AccountInheritance {
        crate::session_accounts::AccountInheritance::from_session(&self.session)
    }

    /// Adopt a parent's account pins and failover toggle (swarm workers).
    pub fn apply_account_inheritance(
        &mut self,
        inheritance: &crate::session_accounts::AccountInheritance,
    ) {
        if inheritance.is_empty() {
            return;
        }
        inheritance.apply_to_session(&mut self.session);
        self.restore_account_pins_from_session();
        self.persist_session_best_effort("inherited account pins");
    }

    /// Persist account moves the provider made on its own (same-provider
    /// failover) and tell clients. Runs after every stream, on success and on
    /// every error exit, because a failed turn can still leave the provider on
    /// another account.
    pub(in crate::agent) fn sync_account_pins_after_stream(
        &mut self,
        event_tx: Option<&mpsc::UnboundedSender<ServerEvent>>,
    ) {
        let (changed, events) = crate::session_accounts::sync_pins_after_stream(
            self.provider.as_ref(),
            &mut self.session,
            &mut self.observed_account_pins,
        );
        if let Some(event_tx) = event_tx {
            for event in events {
                if event_tx.send(event).is_err() {
                    logging::debug("Account change receiver disconnected");
                }
            }
        }
        if changed {
            self.persist_session_best_effort("account failover");
        }
        self.sync_bound_account_route();
    }

    pub(crate) fn on_claude_code(&self) -> bool {
        matches!(self.provider.name(), "Claude Code" | "claude-code")
    }

    /// Whether the provider's own process runs background work, which a switch
    /// to another account would end.
    pub(crate) async fn provider_work_runs(&self) -> bool {
        let tasks = self.provider.native_tasks().await;
        tasks.is_ok_and(|tasks| tasks.iter().any(|task| task.is_running()))
    }

    /// At turn start, return to the preferred account once its usage limit
    /// has reset (the provider decides, locally). Never runs mid-turn.
    pub(in crate::agent) async fn return_account_home_at_turn_start(
        &mut self,
        event_tx: Option<&mpsc::UnboundedSender<ServerEvent>>,
    ) {
        let kind = crate::provider::AccountProviderKind::ClaudeCode;
        let on_claude_code = self.on_claude_code();
        // Leaving an account ends its CLI process. Stay while that process still
        // runs background work, or holds the reply this turn is about to collect.
        if on_claude_code
            && self.provider.account_failover_home(kind).is_some()
            && (self.newest_input_is_wake() || self.provider_work_runs().await)
        {
            return;
        }
        let events = crate::session_accounts::return_home_if_reset(
            self.provider.as_ref(),
            &mut self.session,
            &mut self.observed_account_pins,
        );
        if events.is_empty() {
            return;
        }
        if on_claude_code && self.provider.account_failover_home(kind).is_none() {
            // The CLI transcript belongs to the account being left, and a restart
            // must restore the account the session is back on.
            self.reset_provider_session();
        }
        if let Some(event_tx) = event_tx {
            for event in events {
                if event_tx.send(event).is_err() {
                    logging::debug("Account change receiver disconnected");
                }
            }
        }
        self.sync_bound_account_route();
        self.persist_session_best_effort("account return home");
    }
}
