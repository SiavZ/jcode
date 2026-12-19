// Purpose: Validate and enumerate labeled stores and export one normalized cloud credential.
// Invariants: Allow refreshable expired accounts, reject ambiguous labels and keep secret bytes out of printable traits.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
// └── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
#[cfg(unix)]
use super::files::{read_in, secure_directory};
use super::*;

mod import;
pub use import::*;

/// Cloud-only secret envelope. Deliberately has no Debug, Display, Clone or
/// Serialize implementation. Transport only over an authenticated private channel.
pub struct CloudCredentialTransfer {
    bytes: Vec<u8>,
    label: String,
    provider: TransferProvider,
}

#[path = "../transfer_cloud_lineage.rs"]
mod cloud_lineage;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudEnvelope {
    version: u32,
    provider: TransferProvider,
    label: String,
    credential: serde_json::Value,
}

pub(super) fn cloud_keys(
    provider: TransferProvider,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match provider {
        TransferProvider::OpenAi => (
            "openai_accounts",
            "active_openai_account",
            "access_token",
            "refresh_token",
        ),
        TransferProvider::Claude => (
            "anthropic_accounts",
            "active_anthropic_account",
            "access",
            "refresh",
        ),
    }
}

fn valid_cloud_label(label: &str) -> bool {
    !label.trim().is_empty() && label.len() <= 256 && !label.chars().any(char::is_control)
}

// Normalize only known account fields, never copy arbitrary store contents.
// Expired access tokens are intentional: the receiving runtime may refresh them.
fn cloud_account(
    provider: TransferProvider,
    value: &serde_json::Value,
) -> Result<serde_json::Value, TransferError> {
    let mut normalized = match provider {
        TransferProvider::OpenAi => {
            let account: crate::auth::codex::OpenAiAccount =
                serde_json::from_value(value.clone()).map_err(|_| TransferError::InvalidPayload)?;
            serde_json::to_value(account)
        }
        TransferProvider::Claude => {
            let account: crate::auth::claude::AnthropicAccount =
                serde_json::from_value(value.clone()).map_err(|_| TransferError::InvalidPayload)?;
            serde_json::to_value(account)
        }
    }
    .map_err(|_| TransferError::InvalidPayload)?;
    normalized
        .as_object_mut()
        .ok_or(TransferError::InvalidPayload)?
        .remove("record_id");
    let (_, _, access, refresh) = cloud_keys(provider);
    if !normalized["label"].as_str().is_some_and(valid_cloud_label)
        || !normalized[access]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        || !normalized[refresh]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(TransferError::InvalidPayload);
    }
    Ok(normalized)
}

fn parse_cloud(
    provider: TransferProvider,
    label: &str,
    bytes: &[u8],
) -> Result<CloudEnvelope, TransferError> {
    if bytes.len() > MAX_TRANSFER_BYTES {
        return Err(TransferError::TooLarge);
    }
    let mut envelope: CloudEnvelope =
        serde_json::from_slice(bytes).map_err(|_| TransferError::InvalidPayload)?;
    if envelope.version != 2 {
        return Err(TransferError::UnsupportedVersion);
    }
    if envelope.provider != provider {
        return Err(TransferError::ProviderMismatch);
    }
    if !valid_cloud_label(label) || envelope.label != label {
        return Err(TransferError::LabelMismatch);
    }
    envelope.credential = cloud_account(provider, &envelope.credential)?;
    if envelope.credential["label"].as_str() != Some(label) {
        return Err(TransferError::LabelMismatch);
    }
    Ok(envelope)
}

fn cloud_store(
    bytes: &[u8],
    provider: TransferProvider,
) -> Result<serde_json::Value, TransferError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| TransferError::InvalidStore)?;
    if !value.is_object() {
        return Err(TransferError::InvalidStore);
    }
    if provider == TransferProvider::Claude {
        crate::auth::claude::validate_private_field(&value)
            .map_err(|_| TransferError::InvalidStore)?;
    }
    let (accounts, active, _, _) = cloud_keys(provider);
    if let Some(selection) = value.get(active)
        && !selection.is_null()
        && !selection.as_str().is_some_and(valid_cloud_label)
    {
        return Err(TransferError::InvalidStore);
    }
    if let Some(entries) = value.get(accounts) {
        let entries = entries.as_array().ok_or(TransferError::InvalidStore)?;
        let mut labels = std::collections::HashSet::new();
        for entry in entries {
            let label = entry["label"]
                .as_str()
                .filter(|s| valid_cloud_label(s))
                .ok_or(TransferError::InvalidStore)?;
            if !labels.insert(label) {
                return Err(TransferError::InvalidStore);
            }
            cloud_account(provider, entry).map_err(|_| TransferError::InvalidStore)?;
        }
    }
    Ok(value)
}

/// Export an exact named account, or the runtime-selected/stored-active/first
/// Jcode-owned account. No external discovery, migration, refresh or writes.
pub fn export_cloud_local(
    provider: TransferProvider,
    selected: Option<&str>,
) -> Result<CloudCredentialTransfer, TransferError> {
    let home = crate::storage::jcode_dir().map_err(|_| TransferError::Io)?;
    let runtime = crate::auth::account_store::runtime_active_override(provider.as_str());
    export_cloud_account_at(&home, provider, selected.or(runtime.as_deref()))
}

/// Enumerate all explicitly stored cloud-transferable accounts. Missing stores
/// are normal, but malformed stores must not silently produce partial transfers.
/// This never discovers credentials from other tools or refreshes tokens.
pub fn cloud_accounts_at(home: &Path) -> Result<Vec<(TransferProvider, String)>, TransferError> {
    #[cfg(not(unix))]
    {
        let _ = home;
        Err(TransferError::UnsupportedPlatform)
    }
    #[cfg(unix)]
    {
        let directory = match secure_directory(home, false) {
            Ok(directory) => directory,
            Err(TransferError::Unavailable) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut accounts = Vec::new();
        for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
            let bytes = match read_in(&directory, provider.store_name(), false) {
                Ok(bytes) => bytes,
                Err(TransferError::Unavailable) => continue,
                Err(error) => return Err(error),
            };
            let store = cloud_store(&bytes, provider)?;
            let (key, _, _, _) = cloud_keys(provider);
            if let Some(entries) = store.get(key).and_then(serde_json::Value::as_array) {
                for entry in entries {
                    let label = entry["label"].as_str().ok_or(TransferError::InvalidStore)?;
                    accounts.push((provider, label.to_owned()));
                }
            }
        }
        Ok(accounts)
    }
}

/// Isolated-store export, without runtime overrides. Legacy unlabeled Claude
/// credentials are refused rather than inventing a label or modifying the store.
pub fn export_cloud_account_at(
    home: &Path,
    provider: TransferProvider,
    selected: Option<&str>,
) -> Result<CloudCredentialTransfer, TransferError> {
    #[cfg(not(unix))]
    {
        let _ = (home, provider, selected);
        Err(TransferError::UnsupportedPlatform)
    }
    #[cfg(unix)]
    {
        let directory = secure_directory(home, false)?;
        let bytes = read_in(&directory, provider.store_name(), false)?;
        let store = cloud_store(&bytes, provider)?;
        let (accounts, active, _, _) = cloud_keys(provider);
        let entries = store[accounts]
            .as_array()
            .ok_or(TransferError::Unavailable)?;
        let selection = selected.or(store[active].as_str());
        let account = match selection {
            Some(label) => entries
                .iter()
                .find(|entry| entry["label"].as_str() == Some(label)),
            None => entries.first(),
        }
        .ok_or(TransferError::Unavailable)?;
        let credential = cloud_account(provider, account)?;
        let label = credential["label"]
            .as_str()
            .ok_or(TransferError::InvalidStore)?
            .to_owned();
        let bytes = serde_json::to_vec(&CloudEnvelope {
            version: 2,
            provider,
            label: label.clone(),
            credential,
        })
        .map_err(|_| TransferError::InvalidPayload)?;
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(TransferError::TooLarge);
        }
        Ok(CloudCredentialTransfer {
            bytes,
            label,
            provider,
        })
    }
}
