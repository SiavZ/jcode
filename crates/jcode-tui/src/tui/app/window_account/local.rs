// Purpose: Apply and restore local account pins, update defaults and reconcile turn failover with session state.
// Invariants: Resolve saved identities before binding and keep the window pin distinct from the default route.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
use super::failover::{failover_set_message, failover_word};
use super::*;

impl App {
    /// Local turn start: return to the preferred account once it reset, then
    /// snapshot the provider's pins so the turn end can spot a failover.
    /// Same shared logic as the server agent's turn.
    pub(crate) fn local_account_turn_start(&mut self) -> crate::session_accounts::ObservedPins {
        let provider = self.provider.clone();
        let mut observed = crate::session_accounts::observe_pins(provider.as_ref());
        let events = crate::session_accounts::return_home_if_reset(
            provider.as_ref(),
            &mut self.session,
            &mut observed,
        );
        if !events.is_empty() {
            let _ = self.session.save();
            self.apply_local_account_events(events);
        }
        observed
    }

    /// Local turn end (every exit path): save a failover move and failover
    /// home to the session and tell the user, like the server agent does.
    pub(crate) fn local_account_turn_end(
        &mut self,
        mut observed: crate::session_accounts::ObservedPins,
    ) {
        let provider = self.provider.clone();
        let (changed, events) = crate::session_accounts::sync_pins_after_stream(
            provider.as_ref(),
            &mut self.session,
            &mut observed,
        );
        if changed {
            let _ = self.session.save();
        }
        self.apply_local_account_events(events);
    }

    fn apply_local_account_events(&mut self, events: Vec<crate::protocol::ServerEvent>) {
        for event in events {
            if let crate::protocol::ServerEvent::SessionAccountChanged {
                provider,
                label,
                pinned,
                is_default,
                reason,
                ..
            } = event
            {
                self.handle_session_account_changed(provider, label, pinned, is_default, reason);
            }
        }
    }

    fn apply_local_pin(&mut self, family: &str, label: Option<&str>) -> Result<(), String> {
        self.claude_cli_controls.revision = self.claude_cli_controls.revision.wrapping_add(1);
        let kind = AccountProviderKind::from_key(family).ok_or("unknown provider")?;
        let pin = label
            .map(|label| crate::session_accounts::pin_for_label(kind, label))
            .transpose()
            .map_err(|error| error.to_string())?;
        // A manual choice replaces any automatic "return home" target, on the
        // provider as well as the session (same helper as the server agent).
        crate::session_accounts::apply_manual_pin(
            self.provider.as_ref(),
            &mut self.session,
            kind,
            pin,
        )
        .map_err(|e| e.to_string())?;
        let _ = self.session.save();
        let provider = self.provider.clone();
        tokio::spawn(async move { provider.invalidate_credentials().await });
        let default = stored_default_label(family);
        let resolved = label.map(str::to_string).or_else(|| default.clone());
        self.set_window_account_from_info(&SessionAccountInfo {
            provider: family.to_string(),
            is_default: resolved.is_some() && resolved == default,
            label: resolved,
            pinned: label.is_some(),
            home: None,
        });
        crate::auth::AuthStatus::invalidate_cache();
        self.context_limit = self.provider.context_window() as u64;
        self.context_warning_shown = false;
        let held = match family {
            "claude" => "anthropic",
            CLAUDE_CODE_FAMILY => CLAUDE_CODE_FAMILY,
            _ => "openai",
        };
        self.release_rate_limit_hold_after_credentials_changed(Some(held));
        Ok(())
    }

    /// Local (standalone) resume: push the session's account pins, failover
    /// toggle, and failover home onto the provider, like the server agent's
    /// `restore_account_pins_from_session`. A pin whose identity is gone (or
    /// whose label now names another login) is dropped and the user is told.
    pub(crate) fn restore_local_window_accounts(&mut self) {
        let mut dropped = Vec::new();
        for kind in AccountProviderKind::ALL {
            let key = kind.key();
            match self.session.account_pins.get(key).cloned() {
                Some(pin) => match resolve_local_pin(kind, &pin) {
                    Some(label) => {
                        let mut pin = pin;
                        pin.label = label;
                        if self
                            .provider
                            .set_account_pin(kind, Some(pin.clone()))
                            .is_ok()
                        {
                            self.session.account_pins.insert(key.to_string(), pin);
                        }
                    }
                    None if pin.record_id.is_some() => {
                        if let Err(error) = self.provider.set_account_pin(kind, Some(pin.clone())) {
                            crate::logging::warn(&format!(
                                "Cannot restore {key} saved record: {error}"
                            ));
                        }
                        self.push_display_message(DisplayMessage::error(format!(
                            "Saved account '{}' was removed or replaced; select an account again",
                            pin.label
                        )));
                    }
                    None => {
                        let _ = self.provider.set_account_pin(kind, None);
                        let default = stored_default_label(key);
                        dropped.push((key, pin.label.clone(), default));
                    }
                },
                None => {
                    if self.provider.account_pin(kind).is_some() {
                        let _ = self.provider.set_account_pin(kind, None);
                    }
                }
            }
            self.provider.set_account_failover_home(
                kind,
                self.session.account_failover_home.get(key).cloned(),
            );
        }
        for (key, label, default) in &dropped {
            self.session.account_pins.remove(*key);
            let reason = match default {
                Some(default) => format!(
                    "{label} is no longer available, this window uses the default {default}"
                ),
                None => {
                    format!("{label} is no longer available, this window uses the default account")
                }
            };
            self.push_display_message(DisplayMessage::system(format!("⚡ {reason}")));
        }
        if !dropped.is_empty() {
            let _ = self.session.save();
        }
        self.window_account_failover = self.session.account_failover;
        self.provider
            .set_account_failover(self.session.account_failover);
    }

    fn apply_set_default(&mut self, family: &str, label: &str) -> Result<(), String> {
        let result = match family {
            "claude" => crate::auth::claude::set_active_account(label),
            "openai" => crate::auth::codex::set_active_account(label),
            CLAUDE_CODE_FAMILY => {
                return Err(format!(
                    "the default Claude Code instance comes from [provider.claude_code].default_instance in config.toml (currently {}); use /accounts claude-code switch {label} for this window",
                    crate::auth::claude_code::default_instance_id()
                ));
            }
            _ => return Err(format!("{family} has no stored accounts")),
        };
        result.map_err(|e| e.to_string())?;
        // `set_active_account` also sets the process runtime override, which
        // must not act as a window pin. Unpinned windows read the stored default.
        match family {
            "claude" => crate::auth::claude::set_active_account_override(None),
            _ => crate::auth::codex::set_active_account_override(None),
        }
        let route = if family == "claude" {
            "claude-oauth"
        } else {
            "openai-oauth"
        };
        if let Err(err) = crate::auth::account_pool::sync_order_with_default_route(route) {
            crate::logging::warn(&format!("account pool order sync failed: {err}"));
        }
        crate::auth::AuthStatus::invalidate_cache();
        // An unpinned window follows the new default.
        if let Some(info) = self
            .window_accounts
            .iter_mut()
            .find(|i| i.provider == family)
        {
            if info.pinned {
                info.is_default = info.label.as_deref() == Some(label);
            } else {
                info.label = Some(label.to_string());
                info.is_default = true;
            }
        }
        Ok(())
    }

    pub(in crate::tui::app) fn execute_window_account_command_local(
        &mut self,
        command: AccountCommand,
    ) {
        match command {
            AccountCommand::UseInWindow { provider_id, label } => {
                let Some(family) = account_family(&provider_id) else {
                    self.push_display_message(DisplayMessage::error(format!(
                        "Provider {provider_id} does not support multiple accounts."
                    )));
                    return;
                };
                if !label_exists(family, &label) {
                    self.push_display_message(DisplayMessage::error(format!(
                        "No {} account named {label}.",
                        family_display(family)
                    )));
                    return;
                }
                match self.apply_local_pin(family, Some(&label)) {
                    Ok(()) => {
                        let default = stored_default_label(family);
                        self.push_display_message(DisplayMessage::system(use_in_window_message(
                            &label,
                            default.as_deref(),
                        )));
                        self.set_status_notice(format!("Account: {label} (this window)"));
                    }
                    Err(e) => self.push_display_message(DisplayMessage::error(format!(
                        "Failed to switch account: {e}"
                    ))),
                }
            }
            AccountCommand::SetDefault { provider_id, label } => {
                let Some(family) = account_family(&provider_id) else {
                    return;
                };
                let window = self.window_account(family);
                match self.apply_set_default(family, &label) {
                    Ok(()) => {
                        if window.as_ref().is_none_or(|w| !w.pinned) {
                            let provider = self.provider.clone();
                            tokio::spawn(async move { provider.invalidate_credentials().await });
                        }
                        self.push_display_message(DisplayMessage::system(set_default_message(
                            &label,
                            window.as_ref(),
                        )));
                        self.set_status_notice(format!("Default account: {label}"));
                    }
                    Err(e) => self.push_display_message(DisplayMessage::error(format!(
                        "Failed to set the default account: {e}"
                    ))),
                }
            }
            AccountCommand::Unpin { provider_id } => {
                let families: Vec<&str> = match provider_id.as_deref().and_then(account_family) {
                    Some(family) => vec![family],
                    None => vec!["claude", "openai", CLAUDE_CODE_FAMILY],
                };
                let mut lines = Vec::new();
                for family in families {
                    if let Err(e) = self.apply_local_pin(family, None) {
                        self.push_display_message(DisplayMessage::error(format!(
                            "Failed to unpin {}: {e}",
                            family_display(family)
                        )));
                        continue;
                    }
                    if let Some(default) = stored_default_label(family) {
                        lines.push(format!(
                            "{} in this window follows the default again ({default}).",
                            family_display(family)
                        ));
                    }
                }
                if lines.is_empty() {
                    lines.push("This window now follows the default account.".to_string());
                }
                self.push_display_message(DisplayMessage::system(lines.join("\n")));
                self.set_status_notice("Account: following default");
            }
            AccountCommand::Failover(mode) => {
                if mode != AccountFailoverMode::Status {
                    let enabled = match mode {
                        AccountFailoverMode::On => Some(true),
                        AccountFailoverMode::Off => Some(false),
                        _ => None,
                    };
                    self.window_account_failover = enabled;
                    self.session.account_failover = enabled;
                    // The provider decides whether to fail over; the session
                    // field alone only changes what is displayed.
                    self.provider.set_account_failover(enabled);
                    let _ = self.session.save();
                    self.push_display_message(DisplayMessage::system(failover_set_message(
                        enabled,
                    )));
                    self.set_status_notice(format!(
                        "Account failover: {}",
                        failover_word(self.effective_account_failover())
                    ));
                } else {
                    self.push_display_message(DisplayMessage::system(
                        self.render_account_failover_status(),
                    ));
                }
            }
            _ => {}
        }
    }
}
