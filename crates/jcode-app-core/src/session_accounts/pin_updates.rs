// Purpose: Apply manual account pins, migrate replaced login identities, and copy provider-made account moves and return-home resets into a session.
// Invariants: A manual pin clears the failover home on provider and session, and only a provider pin that changed since the last observation counts as a move.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_accounts/pin_updates.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// └── external: anyhow [runtime]
use super::*;

/// A manual account choice (or unpin with `None`): pin the provider and the
/// session, and clear the automatic return-home target on BOTH so a later
/// reset of the old account cannot undo the choice. Shared by the server
/// agent and local TUI windows. The caller saves the session.
pub fn apply_manual_pin(
    provider: &dyn Provider,
    session: &mut Session,
    kind: AccountProviderKind,
    pin: Option<AccountPin>,
) -> Result<()> {
    if kind == AccountProviderKind::Claude
        && provider.name() == "Claude Code"
        && let Some(pin) = &pin
    {
        let label = resolve_pin(kind, pin)
            .ok_or_else(|| anyhow::anyhow!("Claude account '{}' is unavailable", pin.label))?;
        provider.set_oauth_account(Some(&label))?;
    }
    provider.set_account_pin(kind, pin.clone())?;
    provider.set_account_failover_home(kind, None);
    let key = kind.key().to_string();
    match pin {
        Some(pin) => {
            session.account_pins.insert(key.clone(), pin);
        }
        None => {
            session.account_pins.remove(&key);
        }
    }
    session.account_failover_home.remove(&key);
    Ok(())
}

/// Conditionally migrate a replaced login's identity. The session pin and the
/// failover home are each rewritten from `expected` to `replacement` only when
/// they equal `expected`; the provider instance is only touched when it
/// agrees with the session (same value, or no value at all). An `expected`
/// without a record id (the wire carries only label and identity) matches any
/// record of that label and identity. Unlike
/// [`apply_manual_pin`] this never clears the failover home, so the
/// "return home after reset" target survives the identity swap, and it never
/// overrides a pin or home the user or failover has since moved elsewhere.
/// Returns whether anything changed; the caller saves the session.
pub fn migrate_pin_identity(
    provider: &dyn Provider,
    session: &mut Session,
    kind: AccountProviderKind,
    expected: &AccountPin,
    replacement: &AccountPin,
) -> Result<bool> {
    // Nothing to rewrite when the identity did not actually change.
    if expected == replacement {
        return Ok(false);
    }
    let key = kind.key();
    let same = |pin: Option<&AccountPin>| {
        pin.is_some_and(|pin| {
            pin.label == expected.label
                && pin.identity == expected.identity
                && (expected.record_id.is_none() || pin.record_id == expected.record_id)
        })
    };
    let pin_matches = same(session.account_pins.get(key)) && {
        let provider_pin = provider.account_pin(kind);
        provider_pin.is_none() || same(provider_pin.as_ref())
    };
    let home_matches = same(session.account_failover_home.get(key)) && {
        let provider_home = provider.account_failover_home(kind);
        provider_home.is_none() || same(provider_home.as_ref())
    };
    if !pin_matches && !home_matches {
        return Ok(false);
    }
    // Capture the provider's home first: some runtimes reset it when the pin
    // changes, and a migration must leave it exactly as decided below.
    let target_home = if home_matches {
        Some(replacement.clone())
    } else {
        provider.account_failover_home(kind)
    };
    if pin_matches {
        provider.set_account_pin(kind, Some(replacement.clone()))?;
    }
    if provider.account_failover_home(kind) != target_home {
        provider.set_account_failover_home(kind, target_home);
    }
    if pin_matches {
        session
            .account_pins
            .insert(key.to_string(), replacement.clone());
    }
    if home_matches {
        session
            .account_failover_home
            .insert(key.to_string(), replacement.clone());
    }
    Ok(true)
}

/// Per-provider pin the provider reported after the last pin change or sync.
/// Only a change from this baseline is a move the provider made itself.
pub type ObservedPins = BTreeMap<AccountProviderKind, Option<AccountPin>>;

/// Snapshot the provider's current pins as the baseline for the next sync.
pub fn observe_pins(provider: &dyn Provider) -> ObservedPins {
    AccountProviderKind::ALL
        .into_iter()
        .map(|kind| (kind, provider.account_pin(kind)))
        .collect()
}

/// Copy account moves the provider made on its own (same-provider failover)
/// and its failover home into `session`. Returns whether the session changed
/// (the caller persists it) and the events that tell the user. Shared by the
/// server agent and local TUI turns.
pub fn sync_pins_after_stream(
    provider: &dyn Provider,
    session: &mut Session,
    observed: &mut ObservedPins,
) -> (bool, Vec<crate::protocol::ServerEvent>) {
    let mut changed = false;
    let mut events = Vec::new();
    for kind in AccountProviderKind::ALL {
        let key = kind.key();
        let provider_pin = provider.account_pin(kind);
        let session_pin = session.account_pins.get(key).cloned();
        let provider_home = provider.account_failover_home(kind);
        if provider_home != session.account_failover_home.get(key).cloned() {
            match provider_home {
                Some(home) => {
                    session.account_failover_home.insert(key.to_string(), home);
                }
                None => {
                    session.account_failover_home.remove(key);
                }
            }
            changed = true;
        }
        // Only a change from what the provider reported last is a move.
        // A provider without pin support always reports `None`; that must
        // not erase the session's pin.
        let last = observed.get(&kind).cloned().flatten();
        observed.insert(kind, provider_pin.clone());
        if provider_pin == last || provider_pin == session_pin {
            continue;
        }
        let from = session_pin
            .as_ref()
            .map(|pin| pin.label.clone())
            .or_else(|| default_label(kind))
            .unwrap_or_else(|| "default".to_string());
        let to = provider_pin
            .as_ref()
            .map(|pin| pin.label.clone())
            .or_else(|| default_label(kind))
            .unwrap_or_else(|| "default".to_string());
        crate::logging::info(&format!(
            "Session {} {key} account moved during the request: {from} -> {to}",
            session.id
        ));
        match provider_pin {
            Some(pin) => {
                session.account_pins.insert(key.to_string(), pin);
            }
            None => {
                session.account_pins.remove(key);
            }
        }
        changed = true;
        events.push(account_changed_event_with_pins(
            provider,
            &session.account_pins,
            kind,
            Some(format!("{from} is out of usage, this window moved to {to}")),
        ));
    }
    (changed, events)
}

/// At turn start, return to the preferred account once its usage limit has
/// reset. Updates `session` (the caller persists it when events are
/// returned) and returns the events that tell the user.
pub fn return_home_if_reset(
    provider: &dyn Provider,
    session: &mut Session,
    observed: &mut ObservedPins,
) -> Vec<crate::protocol::ServerEvent> {
    let mut events = Vec::new();
    for kind in provider.return_account_home_if_reset() {
        let key = kind.key();
        let pin = provider.account_pin(kind);
        observed.insert(kind, pin.clone());
        match pin {
            Some(pin) => {
                session.account_pins.insert(key.to_string(), pin);
            }
            None => {
                session.account_pins.remove(key);
            }
        }
        session.account_failover_home.remove(key);
        let label = account_info_with_pins(provider, &session.account_pins, kind)
            .label
            .unwrap_or_else(|| "the preferred account".to_string());
        events.push(account_changed_event_with_pins(
            provider,
            &session.account_pins,
            kind,
            Some(format!("{label} reset, back to preferred account")),
        ));
    }
    events
}
