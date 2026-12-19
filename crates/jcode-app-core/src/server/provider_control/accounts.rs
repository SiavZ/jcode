// Purpose: Handle session account pin, default account, subscribe pin, account failover and usage invalidation requests for a connection's agent.
// Invariants: Pin changes touch only the sender's session, a busy agent gets its pin after the turn, and usage invalidation acknowledges before refreshing usage.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/usage.rs
// └── external: tokio [runtime]
use super::*;

/// Legacy `switch_anthropic_account` (old clients): pin the sender's session
/// only. It never changes the stored default, the process-global override, or
/// any other session. The default changes only via `set_default_account`.
pub(in crate::server) async fn handle_switch_anthropic_account(
    id: u64,
    label: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    supports_session_accounts: bool,
) {
    handle_set_session_account(
        id,
        crate::provider::AccountProviderKind::Claude,
        Some(label),
        agent,
        client_event_tx,
        supports_session_accounts,
    )
    .await;
}

/// Legacy `switch_openai_account`: pin the sender's session only.
pub(in crate::server) async fn handle_switch_openai_account(
    id: u64,
    label: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    supports_session_accounts: bool,
) {
    handle_set_session_account(
        id,
        crate::provider::AccountProviderKind::OpenAi,
        Some(label),
        agent,
        client_event_tx,
        supports_session_accounts,
    )
    .await;
}

pub(in crate::server) fn parse_account_kind(
    id: u64,
    provider: &str,
    label: Option<&str>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Option<crate::provider::AccountProviderKind> {
    let kind = crate::session_accounts::kind_for_request(provider, label);
    if kind.is_none() {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!("Unknown account provider '{provider}' (expected claude or openai)"),
            retry_after_secs: None,
            server_resumes: false,
        });
    }
    kind
}

/// `set_session_account`: pin (or unpin) the sender's session. Wire entry.
pub(in crate::server) async fn handle_set_session_account_request(
    id: u64,
    provider: String,
    label: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    supports_session_accounts: bool,
) {
    let label = label
        .map(|label| label.trim().to_string())
        .filter(|label| !label.is_empty());
    let Some(kind) = parse_account_kind(id, &provider, label.as_deref(), client_event_tx) else {
        return;
    };
    handle_set_session_account(
        id,
        kind,
        label,
        agent,
        client_event_tx,
        supports_session_accounts,
    )
    .await;
}

/// Pin this session to `label` (or unpin with `None`). Only this session's
/// provider instance and persisted session change. Never calls
/// `auth::*::set_active_account` or the runtime override.
async fn handle_set_session_account(
    id: u64,
    kind: crate::provider::AccountProviderKind,
    label: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    send_account_event: bool,
) {
    let pin = match label.as_deref() {
        Some(label) => match crate::session_accounts::pin_for_label(kind, label) {
            Ok(pin) => Some(pin),
            Err(error) => {
                let _ = client_event_tx.send(ServerEvent::Error {
                    id,
                    message: format!(
                        "Failed to switch {} account: {error}",
                        crate::session_accounts::provider_display(kind)
                    ),
                    retry_after_secs: None,
                    server_resumes: false,
                });
                return;
            }
        },
        None => None,
    };
    let pinned_label = pin.as_ref().map(|pin| pin.label.clone());
    let reason = Some(match &pin {
        Some(pin) => format!("this window now uses {}", pin.label),
        None => "this window follows the default account".to_string(),
    });
    let apply = move |agent_guard: &mut Agent,
                      client_event_tx: &mpsc::UnboundedSender<ServerEvent>|
          -> bool {
        let before = (
            agent_guard.provider_name(),
            agent_guard.provider_handle().serving_oauth_account_label(),
        );
        match agent_guard.set_account_pin(kind, pin) {
            Ok(()) => {
                let after = (
                    agent_guard.provider_name(),
                    agent_guard.provider_handle().serving_oauth_account_label(),
                );
                if before != after {
                    let cli = crate::provider::AccountProviderKind::ClaudeCode;
                    if send_account_event && kind != cli && after.0 == "Claude Code" {
                        let provider = agent_guard.provider_handle();
                        let _ = client_event_tx.send(
                            crate::session_accounts::account_changed_event_with_pins(
                                provider.as_ref(),
                                agent_guard.account_pins(),
                                cli,
                                None,
                            ),
                        );
                    }
                    let _ = client_event_tx.send(model_changed_snapshot(0, agent_guard));
                }
                if send_account_event {
                    let provider = agent_guard.provider_handle();
                    let _ = client_event_tx.send(
                        crate::session_accounts::account_changed_event_with_pins(
                            provider.as_ref(),
                            agent_guard.account_pins(),
                            kind,
                            reason,
                        ),
                    );
                }
                true
            }
            Err(error) => {
                let _ = client_event_tx.send(ServerEvent::Error {
                    id,
                    message: format!(
                        "Failed to switch {} account: {error}",
                        crate::session_accounts::provider_display(kind)
                    ),
                    retry_after_secs: None,
                    server_resumes: false,
                });
                false
            }
        }
    };
    let applied = if let Ok(mut agent_guard) = agent.try_lock() {
        apply(&mut agent_guard, client_event_tx)
    } else {
        // A busy session gets its pin once the current turn releases the
        // agent. The refresh below waits for the same lock, so Done follows.
        let agent_for_apply = Arc::clone(agent);
        let tx = client_event_tx.clone();
        let queued_at = log_provider_control_deferred("set_session_account", id);
        let (applied_tx, applied_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let mut agent_guard = agent_for_apply.lock().await;
            log_provider_control_lock_acquired("set_session_account", id, queued_at);
            let applied = apply(&mut agent_guard, &tx);
            log_provider_control_completed("set_session_account", id, queued_at);
            let _ = applied_tx.send(applied);
        });
        let agent = Arc::clone(agent);
        let tx = client_event_tx.clone();
        tokio::spawn(async move {
            if applied_rx.await.unwrap_or(false) {
                spawn_account_switch_refresh(
                    id,
                    crate::session_accounts::runtime_provider_name(kind),
                    pinned_label,
                    agent,
                    tx,
                );
            }
        });
        return;
    };
    if applied {
        spawn_account_switch_refresh(
            id,
            crate::session_accounts::runtime_provider_name(kind),
            pinned_label,
            Arc::clone(agent),
            client_event_tx.clone(),
        );
    }
}

/// `set_default_account`: change the stored default used by new and unpinned
/// sessions. Pinned sessions (including this one, if pinned) keep their pin.
pub(in crate::server) async fn handle_set_default_account(
    id: u64,
    provider: String,
    label: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    supports_session_accounts: bool,
) {
    let label = label.trim().to_string();
    let Some(kind) = parse_account_kind(id, &provider, Some(&label), client_event_tx) else {
        return;
    };
    if let Err(error) = crate::session_accounts::set_default_label(kind, &label) {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: format!(
                "Failed to set default {} account: {error}",
                crate::session_accounts::provider_display(kind)
            ),
            retry_after_secs: None,
            server_resumes: false,
        });
        return;
    }
    if supports_session_accounts && let Ok(agent_guard) = agent.try_lock() {
        let provider = agent_guard.provider_handle();
        let _ = client_event_tx.send(crate::session_accounts::account_changed_event_with_pins(
            provider.as_ref(),
            agent_guard.account_pins(),
            kind,
            Some(format!("{label} is now the default account")),
        ));
    }
    // Unpinned sessions everywhere follow the default, so their credential
    // caches must be dropped (the watcher and the refresh both announce it).
    spawn_account_switch_refresh(
        id,
        crate::session_accounts::runtime_provider_name(kind),
        Some(label),
        Arc::clone(agent),
        client_event_tx.clone(),
    );
}

/// Apply `Subscribe.account_pins` (`--account`) to the session this
/// connection drives. An unknown provider or label never blocks attaching:
/// the window keeps its account and the client is told why.
pub(in crate::server) async fn apply_subscribe_account_pins(
    agent: &Arc<Mutex<Agent>>,
    requested: &[(String, String)],
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if requested.is_empty() {
        return;
    }
    let mut pins = Vec::new();
    let mut rejected = Vec::new();
    for (provider, label) in requested {
        let Some(kind) = crate::session_accounts::kind_for_request(provider, Some(label)) else {
            crate::logging::warn(&format!(
                "Subscribe account pin ignored: unknown provider '{provider}'"
            ));
            continue;
        };
        match crate::session_accounts::pin_for_label(kind, label) {
            Ok(pin) => pins.push((kind, pin)),
            Err(error) => {
                crate::logging::warn(&format!("Subscribe account pin ignored: {error}"));
                rejected.push((kind, label.clone()));
            }
        }
    }
    let mut agent_guard = agent.lock().await;
    for (kind, pin) in pins {
        if let Err(error) = agent_guard.set_account_pin(kind, Some(pin)) {
            crate::logging::warn(&format!("Subscribe account pin failed: {error}"));
        }
    }
    for (kind, label) in rejected {
        let known = crate::session_accounts::stored_labels(kind);
        let info = crate::session_accounts::account_info_with_pins(
            agent_guard.provider_handle().as_ref(),
            agent_guard.account_pins(),
            kind,
        );
        let uses = info
            .label
            .as_deref()
            .map(|current| format!("this window uses {current}"))
            .unwrap_or_else(|| "this window uses the default account".to_string());
        let saved = if known.is_empty() {
            format!(
                "no {} accounts are saved on the server",
                crate::session_accounts::provider_display(kind)
            )
        } else {
            format!("saved: {}", known.join(", "))
        };
        let _ = client_event_tx.send(crate::session_accounts::account_changed_event_with_pins(
            agent_guard.provider_handle().as_ref(),
            agent_guard.account_pins(),
            kind,
            Some(format!(
                "--account {label} was not found on the server ({saved}), {uses}"
            )),
        ));
    }
}

/// `set_account_failover`: per-session same-provider failover toggle.
pub(in crate::server) async fn handle_set_account_failover(
    id: u64,
    enabled: Option<bool>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let apply = move |agent_guard: &mut Agent,
                      client_event_tx: &mpsc::UnboundedSender<ServerEvent>| {
        match agent_guard.set_account_failover(enabled) {
            Ok(()) => {
                let _ = client_event_tx.send(ServerEvent::Done { id });
            }
            Err(error) => {
                let _ = client_event_tx.send(ServerEvent::Error {
                    id,
                    message: format!("Failed to set account failover: {error}"),
                    retry_after_secs: None,
                    server_resumes: false,
                });
            }
        }
    };
    if let Ok(mut agent_guard) = agent.try_lock() {
        apply(&mut agent_guard, client_event_tx);
    } else {
        spawn_deferred_agent_mutation(
            "set_account_failover",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            apply,
        );
    }
}

pub(in crate::server) async fn handle_invalidate_openai_usage(
    id: u64,
    account_label: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    // Only local state changes here. A retry of this request is harmless and
    // cannot spend another reset. Acknowledge after invalidation so a following
    // prompt cannot be rejected by the pre-reset quota cooldown.
    crate::usage::invalidate_openai_usage_reset_state(account_label.as_deref()).await;
    let _ = client_event_tx.send(ServerEvent::Done { id });
    // Push a fresh AccountUsage snapshot (and update the startup snapshot) so
    // the Account router UI reflects the redeemed banked reset immediately.
    super::super::account_usage::request_after_auth_change(0, client_event_tx.clone());
}

pub(in crate::server) async fn handle_invalidate_anthropic_usage(
    id: u64,
    account_label: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    // Local cache and cooldown state only, so retries cannot spend a reset.
    crate::usage::invalidate_anthropic_usage_reset_state(account_label.as_deref());
    let _ = client_event_tx.send(ServerEvent::Done { id });
    super::super::account_usage::request_after_auth_change(0, client_event_tx.clone());
}
