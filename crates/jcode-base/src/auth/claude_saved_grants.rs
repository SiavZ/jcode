// Purpose: Capture a saved record and resolve pins or native snapshots through its verified grant history.
// Invariants: Check home, record, epoch and current digest before following a successor and reject retired or ambiguous aliases.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: jcode_provider_core [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// └── crates/jcode-base/src/usage/tasks.rs
use super::*;
use source_store::{digest, home_key, pair};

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

pub fn source_for_pin(pin: &jcode_provider_core::AccountPin) -> Result<ClaudeRefreshSource> {
    let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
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
