//! Purpose: Keep captured saved Claude grants valid only through verified rotations in their original home.
use super::*;
use std::collections::BTreeMap;

pub(super) const FIELD: &str = "_claude_saved_grants";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ledger {
    home: String,
    records: BTreeMap<String, Grant>,
    #[serde(default)]
    revoked: std::collections::BTreeSet<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    epoch: String,
    refresh: String,
    retired: bool,
    #[serde(default)]
    aliases: std::collections::BTreeSet<String>,
}

fn home_key(home: &std::path::Path) -> Result<String> {
    Ok(external_refresh::fingerprint(&[std::fs::canonicalize(
        home,
    )?
    .as_os_str()
    .as_encoded_bytes()]))
}
fn digest(refresh: &str) -> String {
    external_refresh::fingerprint(&[refresh.as_bytes()])
}
fn pair(access: &str, refresh: &str) -> String {
    external_refresh::fingerprint(&[access.as_bytes(), refresh.as_bytes()])
}

pub(super) fn parse(value: &serde_json::Value) -> Result<Option<Ledger>> {
    let Some(value) = value.get(FIELD) else {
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
pub(super) fn publish(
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
                    .as_ref()
                    .is_some_and(|(record, original)| {
                        record == id && digest(original) == grant.refresh
                    });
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
    output[FIELD] = serde_json::to_value(ledger)?;
    Ok(())
}

fn binding_digest(key: &str) -> String {
    external_refresh::fingerprint(&[b"source-binding", key.as_bytes()])
}
fn retire_bindings(
    revoked: &mut std::collections::BTreeSet<String>,
    value: &serde_json::Value,
    id: &str,
) -> Result<()> {
    for (key, pin) in source_store::bindings(value)? {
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
                    .contains(&binding_digest(&external_refresh::grant_key(refresh)?)),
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
    for (index, row) in auth.anthropic_accounts.iter_mut().enumerate() {
        let id = row
            .record_id
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string());
        store["anthropic_accounts"][index]["record_id"] = id.clone().into();
    }
    publish_at(home, &store.clone(), &auth, store)
}

#[derive(Clone)]
pub struct SavedRefresh {
    pub(super) expected: AnthropicAccount,
    home: String,
    epoch: String,
}
impl SavedRefresh {
    pub(super) fn capture(auth: &JcodeAuthFile, account: &AnthropicAccount) -> Result<Self> {
        let id = account
            .record_id
            .as_ref()
            .context("Saved Claude record has no UUID")?;
        let ledger = auth
            .saved_grants
            .as_ref()
            .context("Saved Claude grant proof is unavailable")?;
        let grant = ledger
            .records
            .get(id)
            .context("Saved Claude grant proof is unavailable")?;
        anyhow::ensure!(
            !grant.retired && grant.refresh == digest(&account.refresh),
            "Saved Claude grant changed"
        );
        Ok(Self {
            expected: account.clone(),
            home: ledger.home.clone(),
            epoch: grant.epoch.clone(),
        })
    }
    pub(in crate::auth) fn pin(&self) -> Result<jcode_provider_core::AccountPin> {
        let account = self.reload()?;
        Ok(jcode_provider_core::AccountPin {
            label: account.label.clone(),
            identity: account_identity(&account),
            record_id: account.record_id,
        })
    }
    pub(in crate::auth) fn reload(&self) -> Result<AnthropicAccount> {
        anyhow::ensure!(
            self.home == home_key(&crate::storage::jcode_dir()?)?,
            "Claude saved source home changed"
        );
        let auth = load_auth_file()?;
        let id = self
            .expected
            .record_id
            .as_ref()
            .context("Saved Claude record has no UUID")?;
        let ledger = auth
            .saved_grants
            .as_ref()
            .context("Saved Claude grant proof is unavailable")?;
        let grant = ledger
            .records
            .get(id)
            .context("Saved Claude grant proof is unavailable")?;
        anyhow::ensure!(
            !grant.retired && grant.epoch == self.epoch,
            "Claude saved source grant was replaced or removed"
        );
        let mut rows = auth
            .anthropic_accounts
            .into_iter()
            .filter(|row| row.record_id.as_ref() == Some(id));
        let row = rows
            .next()
            .context("Claude saved source record was removed")?;
        anyhow::ensure!(
            rows.next().is_none() && digest(&row.refresh) == grant.refresh,
            "Claude saved source grant is ambiguous or changed"
        );
        let email = |account: &AnthropicAccount| {
            account
                .email
                .as_deref()
                .map(str::trim)
                .filter(|email| !email.is_empty())
                .map(str::to_ascii_lowercase)
        };
        anyhow::ensure!(
            !email(&row)
                .zip(email(&self.expected))
                .is_some_and(|(current, expected)| current != expected),
            "Claude saved source identity changed"
        );
        Ok(row)
    }
}

pub(super) fn captured_account_source(
    auth: &JcodeAuthFile,
    account: &AnthropicAccount,
) -> Result<ClaudeRefreshSource> {
    Ok(ClaudeRefreshSource::Saved(SavedRefresh::capture(
        auth, account,
    )?))
}
pub(crate) fn list_accounts_with_refresh_sources()
-> Result<Vec<(AnthropicAccount, ClaudeRefreshSource)>> {
    let auth = load_auth_file()?;
    auth.anthropic_accounts
        .iter()
        .map(|account| Ok((account.clone(), captured_account_source(&auth, account)?)))
        .collect()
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
        {
            if let Some(access) = row["access"].as_str() {
                grant.aliases.insert(pair(access, new_refresh));
            }
        }
    }
    store[FIELD] = serde_json::to_value(ledger)?;
    Ok(())
}

pub fn source_for_pin(pin: &jcode_provider_core::AccountPin) -> Result<ClaudeRefreshSource> {
    let _lock = crate::auth::account_store::lock_store(&crate::storage::jcode_dir()?, "auth.json")?;
    let label = crate::auth::account_pins::resolve_claude(pin)?;
    let auth = load_auth_file()?;
    let row = auth
        .anthropic_accounts
        .iter()
        .find(|row| row.label == label)
        .context("Pinned Claude record disappeared")?;
    captured_account_source(&auth, row)
}

/// An explicitly approved native snapshot may refer to a verified predecessor.
pub(super) fn native_admission(
    credentials: &ClaudeCredentials,
) -> Result<Option<jcode_provider_core::AccountPin>> {
    let auth = load_auth_file()?;
    let Some(ledger) = &auth.saved_grants else {
        return Ok(None);
    };
    let witness = pair(&credentials.access_token, &credentials.refresh_token);
    anyhow::ensure!(
        !ledger.revoked.contains(&witness),
        "Native Claude grant was explicitly replaced"
    );
    let mut matched = ledger
        .records
        .iter()
        .filter(|(_, grant)| grant.aliases.contains(&witness));
    let Some((id, grant)) = matched.next() else {
        return Ok(None);
    };
    anyhow::ensure!(
        matched.next().is_none() && !grant.retired,
        "Native Claude grant was removed, replaced, or is ambiguous"
    );
    let mut rows = auth
        .anthropic_accounts
        .iter()
        .filter(|row| row.record_id.as_ref() == Some(id));
    let row = rows
        .next()
        .context("Native Claude saved record was removed")?;
    anyhow::ensure!(
        rows.next().is_none() && digest(&row.refresh) == grant.refresh,
        "Native Claude grant changed"
    );
    Ok(Some(jcode_provider_core::AccountPin {
        label: row.label.clone(),
        identity: account_identity(row),
        record_id: row.record_id.clone(),
    }))
}

#[cfg(test)]
#[path = "claude_saved_grants_tests.rs"]
mod tests;
