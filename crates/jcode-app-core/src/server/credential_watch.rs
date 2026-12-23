// Purpose: Detect external login changes and publish credential events for affected providers and labels.
// Invariants: Ignore ordinary token rotation and suppress only the provider already announced by the process.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-app-core/src/server/credential_watch/tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/credential_watch/tests.rs
// └── crates/jcode-app-core/src/server/maintenance.rs
//! Detect credential identity changes made outside this server (another jcode
//! process, a CLI account switch, a manual edit of the auth files) and tell
//! every connected client via `BusEvent::CredentialsChanged`, so turns held on
//! the previous account's rate/usage limit resend promptly.
//!
//! Only account identity is fingerprinted (active label plus the account's
//! email/id), never tokens: routine token refresh rewrites the auth file and
//! must not look like an account swap.

use std::collections::BTreeMap;
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CredentialIdentity {
    /// Identity the default (unpinned) route uses, external logins included.
    anthropic: Option<String>,
    openai: Option<String>,
    /// Every stored account: label -> email/id plus refresh fingerprint. A
    /// pinned session uses exactly one of these, so a relogin of that label
    /// must reach it even when the default is unchanged.
    anthropic_accounts: BTreeMap<String, String>,
    openai_accounts: BTreeMap<String, String>,
}

/// One credential change to publish: the provider, and the stored account
/// label when the change is to one account (`None` = the default route).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CredentialChange {
    pub provider: &'static str,
    pub account_label: Option<String>,
}

/// Short, non-reversible fingerprint of a secret. Never log or store the
/// secret itself.
fn secret_fingerprint(secret: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(secret.trim().as_bytes());
    format!("{:x}", digest)[..16].to_string()
}

fn jcode_anthropic_identity() -> Option<(String, String)> {
    let auth = crate::auth::claude::load_auth_file().ok()?;
    let label = crate::auth::claude::active_account_label()?;
    let account = auth.anthropic_accounts.iter().find(|a| a.label == label)?;
    Some((
        format!(
            "{}|{}|{}",
            label,
            account.email.as_deref().unwrap_or(""),
            account.subscription_type.as_deref().unwrap_or("")
        ),
        account.refresh.clone(),
    ))
}

/// Identity of the Claude credential requests actually use. A trusted
/// external login (Claude Code's `~/.claude/.credentials.json`) takes
/// precedence over jcode's accounts, so it must be watched too. For jcode
/// accounts the label/email identity ignores token refreshes. For an external
/// login the refresh token identifies the login, so a plain access-token
/// refresh of the same login is not reported as a change.
fn anthropic_identity() -> Option<String> {
    let jcode = jcode_anthropic_identity();
    match crate::auth::claude::load_credentials() {
        Ok(effective) => {
            if let Some((identity, refresh)) = &jcode
                && !refresh.is_empty()
                && *refresh == effective.refresh_token
            {
                return Some(identity.clone());
            }
            let key = if effective.refresh_token.is_empty() {
                &effective.access_token
            } else {
                &effective.refresh_token
            };
            Some(format!("effective|{}", secret_fingerprint(key)))
        }
        Err(_) => jcode.map(|(identity, _)| identity),
    }
}

fn jcode_openai_identity() -> Option<(String, String)> {
    let auth = crate::auth::codex::load_auth_file().ok()?;
    let label = crate::auth::codex::active_account_label()?;
    let account = auth.openai_accounts.iter().find(|a| a.label == label)?;
    Some((
        format!(
            "{}|{}|{}",
            label,
            account.email.as_deref().unwrap_or(""),
            account.account_id.as_deref().unwrap_or("")
        ),
        account.refresh_token.clone(),
    ))
}

/// Identity of the OpenAI OAuth credential requests actually use (jcode
/// account, trusted legacy Codex `auth.json`, or another external login).
fn openai_identity() -> Option<String> {
    let jcode = jcode_openai_identity();
    match crate::auth::codex::load_oauth_credentials() {
        Ok(effective) => {
            if let Some((identity, refresh)) = &jcode
                && !refresh.is_empty()
                && *refresh == effective.refresh_token
            {
                return Some(identity.clone());
            }
            if let Some(account_id) = effective.account_id.as_deref()
                && !account_id.is_empty()
            {
                return Some(format!("effective|account|{account_id}"));
            }
            let key = if effective.refresh_token.is_empty() {
                &effective.access_token
            } else {
                &effective.refresh_token
            };
            Some(format!("effective|{}", secret_fingerprint(key)))
        }
        Err(_) => jcode.map(|(identity, _)| identity),
    }
}

/// Stored-account identity: the email (or OpenAI account id) when known, so a
/// routine token refresh is not a change. Without one, fall back to a refresh
/// token fingerprint, the only thing that tells two logins apart.
fn stored_account_identity(profile: [Option<&str>; 2], refresh: &str) -> String {
    let known: Vec<&str> = profile
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    if known.is_empty() {
        format!("refresh|{}", secret_fingerprint(refresh))
    } else {
        known.join("|")
    }
}

/// Per-label identity of every stored Claude account.
fn anthropic_account_identities() -> BTreeMap<String, String> {
    crate::auth::claude::load_auth_file()
        .map(|auth| {
            auth.anthropic_accounts
                .into_iter()
                .map(|account| {
                    let identity =
                        stored_account_identity([account.email.as_deref(), None], &account.refresh);
                    (account.label, identity)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Per-label identity of every stored OpenAI account.
fn openai_account_identities() -> BTreeMap<String, String> {
    crate::auth::codex::load_auth_file()
        .map(|auth| {
            auth.openai_accounts
                .into_iter()
                .map(|account| {
                    let identity = stored_account_identity(
                        [account.email.as_deref(), account.account_id.as_deref()],
                        &account.refresh_token,
                    );
                    (account.label, identity)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn current_identity() -> CredentialIdentity {
    CredentialIdentity {
        anthropic: anthropic_identity(),
        openai: openai_identity(),
        anthropic_accounts: anthropic_account_identities(),
        openai_accounts: openai_account_identities(),
    }
}

/// Labels whose stored account identity was added, removed, or changed.
fn changed_labels(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut labels: Vec<String> = before
        .iter()
        .filter(|(label, identity)| after.get(*label) != Some(*identity))
        .map(|(label, _)| label.clone())
        .collect();
    for label in after.keys() {
        if !before.contains_key(label) {
            labels.push(label.clone());
        }
    }
    labels.sort();
    labels.dedup();
    labels
}

/// Every change between two snapshots: one per changed stored account label,
/// plus one label-less change when the default route's identity moved.
pub(super) fn changed_credentials(
    before: &CredentialIdentity,
    after: &CredentialIdentity,
) -> Vec<CredentialChange> {
    let mut changes = Vec::new();
    for (provider, default_changed, before_accounts, after_accounts) in [
        (
            "anthropic",
            before.anthropic != after.anthropic,
            &before.anthropic_accounts,
            &after.anthropic_accounts,
        ),
        (
            "openai",
            before.openai != after.openai,
            &before.openai_accounts,
            &after.openai_accounts,
        ),
    ] {
        let labels = changed_labels(before_accounts, after_accounts);
        if default_changed {
            changes.push(CredentialChange {
                provider,
                account_label: None,
            });
        }
        for label in labels {
            changes.push(CredentialChange {
                provider,
                account_label: Some(label),
            });
        }
    }
    changes
}

/// Providers whose account identity differs between two snapshots.
#[cfg(test)]
pub(super) fn changed_providers(
    before: &CredentialIdentity,
    after: &CredentialIdentity,
) -> Vec<&'static str> {
    let mut changed: Vec<&'static str> = changed_credentials(before, after)
        .into_iter()
        .map(|change| change.provider)
        .collect();
    changed.dedup();
    changed
}

/// Watched providers an in-process `CredentialsChanged` announcement already
/// covers. `None` means every provider.
fn announced_watch_providers(announced: Option<&str>) -> Vec<&'static str> {
    let Some(provider) = announced else {
        return vec!["anthropic", "openai"];
    };
    let provider = provider.trim().to_ascii_lowercase();
    if provider.starts_with("claude") || provider.starts_with("anthropic") {
        vec!["anthropic"]
    } else if provider.starts_with("openai") || provider.starts_with("codex") {
        vec!["openai"]
    } else {
        Vec::new()
    }
}

/// Providers whose change must be published after taking snapshot `now`.
/// `announced` is `Some(provider)` when the snapshot was triggered by an
/// in-process announcement for `provider` (`None` inside means all).
#[cfg(test)]
pub(super) fn providers_to_publish(
    last: &CredentialIdentity,
    now: &CredentialIdentity,
    announced: Option<Option<&str>>,
) -> Vec<&'static str> {
    let mut providers: Vec<&'static str> = changes_to_publish(last, now, announced)
        .into_iter()
        .map(|change| change.provider)
        .collect();
    providers.dedup();
    providers
}

/// Changes that must be published after taking snapshot `now`, one per
/// changed account label. See `providers_to_publish` for `announced`.
pub(super) fn changes_to_publish(
    last: &CredentialIdentity,
    now: &CredentialIdentity,
    announced: Option<Option<&str>>,
) -> Vec<CredentialChange> {
    let suppressed = announced.map(announced_watch_providers).unwrap_or_default();
    changed_credentials(last, now)
        .into_iter()
        .filter(|change| !suppressed.contains(&change.provider))
        .collect()
}

/// Drop local state tied to the previous login of `provider`, then tell every
/// client. Mirrors the in-process auth-change path, scoped to the provider
/// whose login changed: a relogin often reuses the label, so the old login's
/// usage snapshot and usage-limit marker would otherwise gate the new one.
#[cfg(test)]
fn apply_external_change(provider: &'static str) {
    apply_external_credential_change(&CredentialChange {
        provider,
        account_label: None,
    });
}

fn apply_external_credential_change(change: &CredentialChange) {
    let provider = change.provider;
    let account_label = change.account_label.clone();
    crate::logging::info(&format!(
        "Credential identity changed on disk for {provider} (account {}); notifying clients",
        account_label.as_deref().unwrap_or("default")
    ));
    crate::auth::AuthStatus::invalidate_cache();
    match provider {
        "anthropic" => {
            if account_label.is_none() {
                crate::usage::invalidate_active_anthropic_usage();
            }
            crate::provider::clear_claude_provider_unavailability_for_account_label(
                account_label.as_deref(),
            );
        }
        "openai" => {
            let label = account_label
                .clone()
                .or_else(crate::auth::codex::active_account_label);
            crate::provider::clear_openai_provider_unavailability_for_account_label(
                label.as_deref(),
            );
            crate::provider::clear_all_model_unavailability_for_account();
        }
        _ => {}
    }
    crate::bus::Bus::global().publish(crate::bus::BusEvent::CredentialsChanged {
        provider: Some(provider.to_string()),
        account_label,
    });
}

pub(super) fn spawn() {
    tokio::spawn(async move {
        let mut bus_rx = crate::bus::Bus::global().subscribe();
        let mut last = tokio::task::spawn_blocking(current_identity)
            .await
            .unwrap_or_default();
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            let announced: Option<Option<String>> = tokio::select! {
                _ = interval.tick() => None,
                event = bus_rx.recv() => match event {
                    Ok(crate::bus::BusEvent::CredentialsChanged { provider, .. }) => Some(provider),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
            };
            let Ok(now) = tokio::task::spawn_blocking(current_identity).await else {
                continue;
            };
            // An in-process login/switch already announced its own provider's
            // change, so only that provider is skipped. Changes to other
            // providers in the same window are still published.
            let announced = announced.as_ref().map(|provider| provider.as_deref());
            for change in changes_to_publish(&last, &now, announced) {
                apply_external_credential_change(&change);
            }
            last = now;
        }
    });
}

#[cfg(test)]
mod tests;
