// Purpose: Validate and atomically publish Claude source bindings, grant lineage and saved accounts in one file.
// Invariants: Derive authority from locked local state, retire replaced aliases and update the usage index only after persistence.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: jcode_provider_core [test]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// └── crates/jcode-base/src/auth/claude_source_store_tests.rs
use super::{Bindings, Grant, JcodeAuthFile, Ledger, jcode_path};
use anyhow::{Context, Result};
#[cfg(test)]
use jcode_provider_core::AccountPin;

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const FIELD: &str = "_claude_source_bindings";

pub(super) fn bindings(value: &Value) -> Result<Bindings> {
    anyhow::ensure!(value.is_object(), "Invalid Claude auth container");
    let bindings = match value.get(FIELD) {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|_| anyhow::anyhow!("Invalid private Claude source bindings"))?,
        None => Bindings::new(),
    };
    validate(&bindings)?;
    Ok(bindings)
}

pub(in crate::auth) fn validate_private_field(value: &Value) -> Result<()> {
    bindings(value)?;
    parse(value)?;
    Ok(())
}

fn validate(bindings: &Bindings) -> Result<()> {
    for (key, pin) in bindings {
        anyhow::ensure!(
            key.strip_prefix("claude-grant:").unwrap_or(key).len() == 64
                && hex::decode(key.strip_prefix("claude-grant:").unwrap_or(key)).is_ok(),
            "Invalid private Claude source key"
        );
        anyhow::ensure!(
            pin.record_id
                .as_deref()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()),
            "Private Claude source binding requires a record UUID"
        );
    }
    Ok(())
}

pub(super) fn save(auth: &JcodeAuthFile, additions: &Bindings) -> Result<()> {
    let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let path = jcode_path()?;
    let current: Value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .context("Could not read current Claude auth container")?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(error.into()),
    };
    let mut retained = bindings(&current)?;
    let current_ids: BTreeSet<&str> = current["anthropic_accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|account| account["record_id"].as_str())
        .collect();
    for account in &auth.anthropic_accounts {
        if let Some(id) = account.record_id.as_deref() {
            anyhow::ensure!(
                !retained
                    .values()
                    .any(|pin| pin.record_id.as_deref() == Some(id))
                    || current_ids.contains(id),
                "A removed Claude source record cannot be restored by a stale write"
            );
        }
    }
    validate(additions)?;
    for (key, pin) in additions {
        anyhow::ensure!(
            auth.anthropic_accounts
                .iter()
                .filter(|account| account.record_id == pin.record_id)
                .count()
                == 1,
            "Claude source admission record is unavailable or ambiguous"
        );
        if let Some(previous) = retained.get(key) {
            anyhow::ensure!(
                previous.record_id == pin.record_id,
                "Claude source admission record was replaced"
            );
        }
        retained.insert(key.clone(), pin.clone());
    }
    // Only on-disk local proofs and checked admission deltas are authoritative.
    let mut clean = auth.clone();
    clean.anthropic = None;
    for account in &mut clean.anthropic_accounts {
        if account.record_id.is_none() {
            account.record_id = Some(uuid::Uuid::new_v4().to_string());
        }
    }
    clean.source_bindings.clear();
    let mut value = serde_json::to_value(&clean)?;
    publish(&current, &clean, &mut value)?;
    if !retained.is_empty() {
        value[FIELD] = serde_json::to_value(retained)?;
    }
    #[cfg(test)]
    checkpoint(Phase::BeforePrimaryWrite)?;
    crate::storage::write_json_secret(&path, &value)?;
    crate::usage::update_anthropic_usage_credentials_with_active(
        auth.anthropic_accounts
            .iter()
            .map(|account| (account.label.as_str(), account.access.as_str())),
        auth.active_anthropic_account.clone(),
    );
    Ok(())
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::auth) enum Phase {
    BeforePrimaryWrite,
    SourcePublished,
}

#[cfg(test)]
type PhaseHook = fn(Phase) -> Result<()>;

#[cfg(test)]
thread_local! {
    static HOOK: std::cell::Cell<Option<PhaseHook>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(in crate::auth) struct TestHook(Option<PhaseHook>);

#[cfg(test)]
impl TestHook {
    pub(in crate::auth) fn set(hook: fn(Phase) -> Result<()>) -> Self {
        Self(HOOK.with(|current| current.replace(Some(hook))))
    }
}

#[cfg(test)]
impl Drop for TestHook {
    fn drop(&mut self) {
        HOOK.with(|current| current.set(self.0));
    }
}

#[cfg(test)]
pub(super) fn checkpoint(phase: Phase) -> Result<()> {
    HOOK.with(|current| current.get().map_or(Ok(()), |hook| hook(phase)))
}

#[cfg(test)]
#[path = "claude_source_store_tests.rs"]
mod tests;

pub(super) fn fingerprint(parts: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part);
    }
    hex::encode(digest.finalize())
}

pub(super) fn grant_key(refresh_token: &str) -> Result<String> {
    anyhow::ensure!(
        !refresh_token.is_empty(),
        "No refresh token available for approved Claude source"
    );
    let home = std::fs::canonicalize(crate::storage::jcode_dir()?)?;
    Ok(format!(
        "claude-grant:{}",
        fingerprint(&[
            home.as_os_str().as_encoded_bytes(),
            b"claude",
            refresh_token.as_bytes(),
        ])
    ))
}

const GRANTS_FIELD: &str = "_claude_saved_grants";

pub(super) fn home_key(home: &std::path::Path) -> Result<String> {
    Ok(fingerprint(&[std::fs::canonicalize(home)?
        .as_os_str()
        .as_encoded_bytes()]))
}
pub(super) fn digest(refresh: &str) -> String {
    fingerprint(&[refresh.as_bytes()])
}
pub(super) fn pair(access: &str, refresh: &str) -> String {
    fingerprint(&[access.as_bytes(), refresh.as_bytes()])
}

fn parse(value: &serde_json::Value) -> Result<Option<Ledger>> {
    let Some(value) = value.get(GRANTS_FIELD) else {
        return Ok(None);
    };
    let ledger: Ledger = serde_json::from_value(value.clone())
        .map_err(|_| anyhow::anyhow!("Invalid private saved Claude grants"))?;
    let hash = |s: &str| s.len() == 64 && hex::decode(s).is_ok();
    anyhow::ensure!(
        hash(&ledger.home)
            && ledger.revoked.iter().all(|value| hash(value))
            && ledger
                .records
                .iter()
                .all(|(id, grant)| uuid::Uuid::parse_str(id).is_ok()
                    && uuid::Uuid::parse_str(&grant.epoch).is_ok()
                    && hash(&grant.refresh)
                    && grant.aliases.iter().all(|alias| hash(alias))),
        "Invalid private saved Claude grants"
    );
    Ok(Some(ledger))
}

pub(super) fn read(value: &serde_json::Value, home: &std::path::Path) -> Result<Option<Ledger>> {
    let ledger = parse(value)?;
    let home = home_key(home)?;
    Ok(ledger.filter(|ledger| ledger.home == home))
}

/// The writer compares on-disk generations; serde input never carries write authority.
fn publish(
    current: &serde_json::Value,
    auth: &JcodeAuthFile,
    output: &mut serde_json::Value,
) -> Result<()> {
    publish_at(&crate::storage::jcode_dir()?, current, auth, output)
}

fn publish_at(
    home: &std::path::Path,
    current: &serde_json::Value,
    auth: &JcodeAuthFile,
    output: &mut serde_json::Value,
) -> Result<()> {
    let mut ledger = read(current, home)?.unwrap_or(Ledger {
        home: home_key(home)?,
        records: BTreeMap::new(),
        revoked: std::collections::BTreeSet::new(),
    });
    for (id, grant) in &mut ledger.records {
        let mut matches = auth
            .anthropic_accounts
            .iter()
            .filter(|row| row.record_id.as_deref() == Some(id));
        let row = matches.next();
        anyhow::ensure!(
            matches.next().is_none(),
            "Saved Claude record UUID is ambiguous"
        );
        if let Some(row) = row {
            anyhow::ensure!(
                !grant.retired,
                "A removed Claude grant cannot be restored by a stale write"
            );
            let next = digest(&row.refresh);
            if auth.retired_grants.contains(id) {
                grant.epoch = uuid::Uuid::new_v4().to_string();
                ledger.revoked.extend(grant.aliases.iter().cloned());
                retire_bindings(&mut ledger.revoked, current, id)?;
                grant.aliases.clear();
            }
            if next != grant.refresh {
                let verified = auth
                    .verified_refresh
                    .iter()
                    .any(|(record, original)| record == id && digest(original) == grant.refresh);
                if !verified {
                    grant.epoch = uuid::Uuid::new_v4().to_string();
                    ledger.revoked.extend(grant.aliases.iter().cloned());
                    retire_bindings(&mut ledger.revoked, current, id)?;
                    grant.aliases.clear();
                }
                grant.refresh = next;
            }
            grant.aliases.insert(pair(&row.access, &row.refresh));
        } else {
            grant.retired = true;
        }
    }
    for row in &auth.anthropic_accounts {
        let id = row
            .record_id
            .as_ref()
            .context("Saved Claude grant requires a record UUID")?;
        ledger.records.entry(id.clone()).or_insert_with(|| Grant {
            epoch: uuid::Uuid::new_v4().to_string(),
            refresh: digest(&row.refresh),
            retired: false,
            aliases: std::collections::BTreeSet::from([pair(&row.access, &row.refresh)]),
        });
    }
    output[GRANTS_FIELD] = serde_json::to_value(ledger)?;
    Ok(())
}

fn binding_digest(key: &str) -> String {
    fingerprint(&[b"source-binding", key.as_bytes()])
}
fn retire_bindings(
    revoked: &mut std::collections::BTreeSet<String>,
    value: &serde_json::Value,
    id: &str,
) -> Result<()> {
    for (key, pin) in bindings(value)? {
        if pin.record_id.as_deref() == Some(id) {
            revoked.insert(binding_digest(&key));
        }
    }
    Ok(())
}
pub(super) fn check_source_binding(auth: &JcodeAuthFile, key: &str, refresh: &str) -> Result<()> {
    if let Some(ledger) = &auth.saved_grants {
        anyhow::ensure!(
            !ledger.revoked.contains(&binding_digest(key)),
            "Claude source grant was explicitly replaced"
        );
        if !refresh.is_empty() {
            anyhow::ensure!(
                !ledger
                    .revoked
                    .contains(&binding_digest(&grant_key(refresh)?)),
                "Claude source grant was explicitly replaced"
            );
        }
    }
    Ok(())
}
pub(in crate::auth) fn initialize_transfer_grants(
    home: &std::path::Path,
    store: &mut serde_json::Value,
) -> Result<()> {
    let mut auth: JcodeAuthFile = serde_json::from_value(store.clone())?;
    auth.anthropic_accounts
        .retain(|row| row.record_id.is_some());
    publish_at(home, &store.clone(), &auth, store)
}

/// A baseline-checked return is a verified successor; incoming private fields are ignored.
pub(in crate::auth) fn transfer_lineage(
    home: &std::path::Path,
    store: &mut serde_json::Value,
    previous: &serde_json::Value,
    new_refresh: &str,
    verified: bool,
) -> Result<()> {
    let Some(id) = previous["record_id"].as_str() else {
        return Ok(());
    };
    let Some(mut ledger) = read(store, home)? else {
        return Ok(());
    };
    if let Some(grant) = ledger.records.get_mut(id) {
        anyhow::ensure!(
            !grant.retired
                && grant.refresh
                    == digest(
                        previous["refresh"]
                            .as_str()
                            .context("Invalid previous Claude refresh")?
                    ),
            "Claude return grant changed"
        );
        if !verified {
            grant.epoch = uuid::Uuid::new_v4().to_string();
            ledger.revoked.extend(grant.aliases.iter().cloned());
            retire_bindings(&mut ledger.revoked, store, id)?;
            grant.aliases.clear();
        }
        grant.refresh = digest(new_refresh);
        if let Some(row) = store["anthropic_accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["record_id"].as_str() == Some(id))
            && let Some(access) = row["access"].as_str()
        {
            grant.aliases.insert(pair(access, new_refresh));
        }
    }
    store[GRANTS_FIELD] = serde_json::to_value(ledger)?;
    Ok(())
}
