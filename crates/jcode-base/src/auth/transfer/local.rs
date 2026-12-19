// Purpose: Export a selected local credential and import a bounded versioned envelope into an unused store.
// Invariants: Validate selection, token expiry and payload shape, omit unrelated account fields and refuse to replace an existing store.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// └── crates/jcode-base/src/auth/transfer/tests/local.rs
use super::files::{read_store, secure_publish};
use super::*;

/// Secret bytes, intentionally without Debug, Display, Clone or Serialize.
/// Do not log these bytes, put them in argv, or persist a transport copy.
pub struct CredentialTransfer {
    bytes: Vec<u8>,
}

impl CredentialTransfer {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    version: u32,
    provider: TransferProvider,
    credential: T,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenAiCredential {
    access_token: String,
    refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeCredential {
    access: String,
    refresh: String,
    expires: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subscription_type: Option<String>,
}

fn validate_tokens(access: &str, refresh: &str, expires: Option<i64>) -> Result<(), TransferError> {
    if access.trim().is_empty() || refresh.trim().is_empty() {
        return Err(TransferError::InvalidPayload);
    }
    if expires.is_some_and(|expiry| expiry <= chrono::Utc::now().timestamp_millis()) {
        return Err(TransferError::Expired);
    }
    Ok(())
}

fn serialize<T: Serialize>(
    provider: TransferProvider,
    credential: T,
) -> Result<CredentialTransfer, TransferError> {
    let bytes = serde_json::to_vec(&Envelope {
        version: TRANSFER_VERSION,
        provider,
        credential,
    })
    .map_err(|_| TransferError::InvalidPayload)?;
    if bytes.len() > MAX_TRANSFER_BYTES {
        return Err(TransferError::TooLarge);
    }
    Ok(CredentialTransfer { bytes })
}

/// Read-only availability, without refresh, migration or external discovery.
/// A missing/expired login is unavailable. Malformed stores remain errors.
pub fn available_local(provider: TransferProvider) -> Result<bool, TransferError> {
    match export_local(provider) {
        Ok(_) => Ok(true),
        Err(TransferError::Unavailable | TransferError::Expired) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Read-only availability in an explicitly isolated Jcode data directory.
pub fn available_at(home: &Path, provider: TransferProvider) -> Result<bool, TransferError> {
    match export_at(home, provider) {
        Ok(_) => Ok(true),
        Err(TransferError::Unavailable | TransferError::Expired) => Ok(false),
        Err(error) => Err(error),
    }
}

fn validate_labels<'a>(labels: impl Iterator<Item = &'a str>) -> Result<(), TransferError> {
    let mut seen = std::collections::HashSet::new();
    for label in labels {
        if label.trim().is_empty() || !seen.insert(label) {
            return Err(TransferError::InvalidStore);
        }
    }
    Ok(())
}

/// Export exactly the runtime-selected, stored-active, or first account, in that
/// order. An invalid explicit/active selection is refused, never substituted.
pub fn export_local(provider: TransferProvider) -> Result<CredentialTransfer, TransferError> {
    let home = crate::storage::jcode_dir().map_err(|_| TransferError::Io)?;
    let selected = crate::auth::account_store::runtime_active_override(provider.as_str());
    export_account_at(&home, provider, selected.as_deref())
}

/// Isolated-store equivalent of export, without process-global account overrides.
pub fn export_at(
    home: &Path,
    provider: TransferProvider,
) -> Result<CredentialTransfer, TransferError> {
    export_account_at(home, provider, None)
}

/// Read a specifically selected account, or the stored-active/first account.
/// `home` is a Jcode data directory, not a user home or external tool directory.
pub fn export_account_at(
    home: &Path,
    provider: TransferProvider,
    selected: Option<&str>,
) -> Result<CredentialTransfer, TransferError> {
    let bytes = read_store(&home.join(provider.store_name()))?;
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(TransferError::InvalidStore);
    }
    match provider {
        TransferProvider::OpenAi => {
            let store: crate::auth::codex::JcodeOpenAiAuthFile =
                serde_json::from_slice(&bytes).map_err(|_| TransferError::InvalidStore)?;
            validate_labels(
                store
                    .openai_accounts
                    .iter()
                    .map(|account| account.label.as_str()),
            )?;
            let label = selected.or(store.active_openai_account.as_deref());
            let account = match label {
                Some(label) => store
                    .openai_accounts
                    .iter()
                    .find(|account| account.label == label),
                None => store.openai_accounts.first(),
            }
            .ok_or(TransferError::Unavailable)?;
            let expires_at = account.expires_at.or_else(|| {
                crate::auth::codex::expires_at_from_access_token(&account.access_token)
            });
            validate_tokens(&account.access_token, &account.refresh_token, expires_at)?;
            serialize(
                provider,
                OpenAiCredential {
                    access_token: account.access_token.clone(),
                    refresh_token: account.refresh_token.clone(),
                    id_token: account.id_token.clone(),
                    account_id: account.account_id.clone(),
                    expires_at,
                },
            )
        }
        TransferProvider::Claude => {
            // Read legacy accounts without invoking the mutating migration loader.
            let value: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|_| TransferError::InvalidStore)?;
            crate::auth::claude::validate_private_field(&value)
                .map_err(|_| TransferError::InvalidStore)?;
            #[derive(Deserialize)]
            struct Store {
                #[serde(default)]
                anthropic_accounts: Vec<crate::auth::claude::AnthropicAccount>,
                active_anthropic_account: Option<String>,
                anthropic: Option<Legacy>,
            }
            #[derive(Deserialize)]
            struct Legacy {
                access: String,
                refresh: String,
                expires: i64,
            }
            let store: Store =
                serde_json::from_slice(&bytes).map_err(|_| TransferError::InvalidStore)?;
            validate_labels(
                store
                    .anthropic_accounts
                    .iter()
                    .map(|account| account.label.as_str()),
            )?;
            let label = selected.or(store.active_anthropic_account.as_deref());
            let credential = if store.anthropic_accounts.is_empty() && label.is_none() {
                let legacy = store.anthropic.ok_or(TransferError::Unavailable)?;
                ClaudeCredential {
                    access: legacy.access,
                    refresh: legacy.refresh,
                    expires: legacy.expires,
                    scopes: Vec::new(),
                    subscription_type: None,
                }
            } else {
                let account = match label {
                    Some(label) => store
                        .anthropic_accounts
                        .iter()
                        .find(|account| account.label == label),
                    None => store.anthropic_accounts.first(),
                }
                .ok_or(TransferError::Unavailable)?;
                ClaudeCredential {
                    access: account.access.clone(),
                    refresh: account.refresh.clone(),
                    expires: account.expires,
                    scopes: account.scopes.clone(),
                    subscription_type: account.subscription_type.clone(),
                }
            };
            validate_tokens(
                &credential.access,
                &credential.refresh,
                Some(credential.expires),
            )?;
            serialize(provider, credential)
        }
    }
}

/// Validate a bounded versioned payload and atomically create the selected
/// provider's store. Never merges with or replaces an existing destination.
pub fn import_local(provider: TransferProvider, bytes: &[u8]) -> Result<(), TransferError> {
    let home = crate::storage::jcode_dir().map_err(|_| TransferError::Io)?;
    import_at(&home, provider, bytes)?;
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

pub fn import_at(
    home: &Path,
    provider: TransferProvider,
    bytes: &[u8],
) -> Result<(), TransferError> {
    if bytes.len() > MAX_TRANSFER_BYTES {
        return Err(TransferError::TooLarge);
    }
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(TransferError::InvalidPayload);
    }
    let envelope: Envelope<Box<serde_json::value::RawValue>> =
        serde_json::from_slice(bytes).map_err(|_| TransferError::InvalidPayload)?;
    if envelope.version != TRANSFER_VERSION {
        return Err(TransferError::UnsupportedVersion);
    }
    if envelope.provider != provider {
        return Err(TransferError::ProviderMismatch);
    }
    if !envelope.credential.get().starts_with('{') {
        return Err(TransferError::InvalidPayload);
    }
    let store = match provider {
        TransferProvider::OpenAi => {
            let mut credential: OpenAiCredential = serde_json::from_str(envelope.credential.get())
                .map_err(|_| TransferError::InvalidPayload)?;
            credential.expires_at = credential.expires_at.or_else(|| {
                crate::auth::codex::expires_at_from_access_token(&credential.access_token)
            });
            validate_tokens(
                &credential.access_token,
                &credential.refresh_token,
                credential.expires_at,
            )?;
            serde_json::to_vec(&crate::auth::codex::JcodeOpenAiAuthFile {
                openai_accounts: vec![crate::auth::codex::OpenAiAccount {
                    record_id: None,
                    label: "openai-otter".into(),
                    access_token: credential.access_token,
                    refresh_token: credential.refresh_token,
                    id_token: credential.id_token,
                    account_id: credential.account_id,
                    expires_at: credential.expires_at,
                    email: None,
                }],
                active_openai_account: Some("openai-otter".into()),
            })
        }
        TransferProvider::Claude => {
            let credential: ClaudeCredential = serde_json::from_str(envelope.credential.get())
                .map_err(|_| TransferError::InvalidPayload)?;
            validate_tokens(
                &credential.access,
                &credential.refresh,
                Some(credential.expires),
            )?;
            #[derive(Serialize)]
            struct Store {
                anthropic_accounts: Vec<crate::auth::claude::AnthropicAccount>,
                active_anthropic_account: &'static str,
            }
            serde_json::to_vec(&Store {
                anthropic_accounts: vec![crate::auth::claude::AnthropicAccount {
                    record_id: None,
                    label: "claude-otter".into(),
                    access: credential.access,
                    refresh: credential.refresh,
                    expires: credential.expires,
                    email: None,
                    scopes: credential.scopes,
                    subscription_type: credential.subscription_type,
                }],
                active_anthropic_account: "claude-otter",
            })
        }
    }
    .map_err(|_| TransferError::InvalidPayload)?;
    secure_publish(home, provider.store_name(), &store)
}
