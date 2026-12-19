// Purpose: Import an authorized handoff or a returning credential into a locked account store.
// Invariants: Check identity, departure evidence or expiry as required, retain unrelated fields and recheck the store before publication.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud_identity.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// └── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
#[cfg(unix)]
use super::super::{cloud_identity::*, files::publish_in};
use super::*;

/// Merge one labeled cloud credential, preserving unrelated accounts, unknown
/// store fields and an existing active selection (including explicit null).
///
/// Read/merge/publication holds the shared account-store lock used by current
/// provider writers. Older binaries and external editors do not honor this lock:
/// quiesce them before importing. A byte recheck detects most such interference,
/// but cannot close the final check/rename race against a noncooperating writer.
///
/// Same-label updates need a matching nonempty OpenAI account_id or Claude email,
/// with all other identity hints unchanged. These are UNVERIFIED stored hints,
/// not authentication evidence: only accept trusted, authenticated transports.
/// Changed tokens also need a strictly newer known expiry, otherwise the return
/// may be stale and is refused. Expiry ordering is not proof of token lineage.
/// For stale-return protection or identity-less accounts use import_cloud_return_at.
/// No method can prove refresh-token lineage offline or prevent server-side
/// rotation conflicts. Do not keep both copies refreshing simultaneously.
pub fn import_cloud_at(
    home: &Path,
    provider: TransferProvider,
    expected_label: &str,
    bytes: &[u8],
) -> Result<(), TransferError> {
    import_cloud_inner(home, provider, expected_label, bytes, None, false)
}

/// Explicit handoff replaces a stale destination copy of the same identity.
/// Unlike a return/merge, the authenticated source is authoritative, including
/// for accounts without identity hints or with equal access-token expiries.
/// Call only after the user has requested transferring their accounts.
pub fn import_cloud_handoff_at(
    home: &Path,
    provider: TransferProvider,
    expected_label: &str,
    bytes: &[u8],
) -> Result<(), TransferError> {
    import_cloud_inner(home, provider, expected_label, bytes, None, true)
}

/// Return updated tokens only if the destination credential still exactly
/// matches the original export. This permits identity-less accounts, provided
/// identity hints remain unchanged, and refuses intervening local token rotation.
/// Retain the actual departure envelope privately until return; never log it.
/// Do NOT take a fresh local export on return as a substitute: that does not
/// establish the cloud credential's lineage and could restore a replaced login.
/// The writer-lock and authenticated-transport requirements above apply.
pub fn import_cloud_return_at(
    home: &Path,
    provider: TransferProvider,
    expected_label: &str,
    bytes: &[u8],
    original: &CloudCredentialTransfer,
) -> Result<(), TransferError> {
    let baseline = parse_cloud(provider, expected_label, original.as_bytes())?;
    import_cloud_inner(
        home,
        provider,
        expected_label,
        bytes,
        Some(baseline.credential),
        false,
    )
}

pub fn import_cloud_local(
    provider: TransferProvider,
    expected_label: &str,
    bytes: &[u8],
) -> Result<(), TransferError> {
    let home = crate::storage::jcode_dir().map_err(|_| TransferError::Io)?;
    import_cloud_at(&home, provider, expected_label, bytes)
}

fn import_cloud_inner(
    home: &Path,
    provider: TransferProvider,
    label: &str,
    bytes: &[u8],
    baseline: Option<serde_json::Value>,
    authoritative: bool,
) -> Result<(), TransferError> {
    let envelope = parse_cloud(provider, label, bytes)?;
    #[cfg(not(unix))]
    {
        let _ = (home, envelope, baseline, authoritative);
        Err(TransferError::UnsupportedPlatform)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let directory = secure_directory(home, true)?;
        if directory.metadata().map_err(|_| TransferError::Io)?.mode() & 0o022 != 0 {
            return Err(TransferError::UnsafePath);
        }
        let _lock = crate::auth::account_store::lock_store(home, provider.store_name())
            .map_err(|_| TransferError::Io)?;
        let original = match read_in(&directory, provider.store_name(), true) {
            Ok(bytes) => Some(bytes),
            Err(TransferError::Unavailable) => None,
            Err(error) => return Err(error),
        };
        let mut store = match &original {
            Some(bytes) => cloud_store(bytes, provider)?,
            None => serde_json::json!({}),
        };
        let (accounts, active, _, _) = cloud_keys(provider);
        // A legacy Claude login has no stable original label. Do not silently
        // supersede it by selecting a new named account; let normal login migrate it.
        if provider == TransferProvider::Claude
            && !store["anthropic"].is_null()
            && store[accounts]
                .as_array()
                .is_none_or(|entries| entries.is_empty())
        {
            return Err(TransferError::InvalidStore);
        }
        let mut claude_transition = None;
        let entries = store
            .as_object_mut()
            .ok_or(TransferError::InvalidStore)?
            .entry(accounts)
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .ok_or(TransferError::InvalidStore)?;
        if let Some(existing) = entries
            .iter_mut()
            .find(|entry| entry["label"].as_str() == Some(label))
        {
            let old = cloud_account(provider, existing)?;
            // Explicit handoff: a destination copy with no identity hints at all
            // (older stores) is stale data for this label, not a different account.
            let old_identityless = !identity_hints_present(provider, &old);
            if !(authoritative && old_identityless)
                && !identity_hints_match(provider, &old, &envelope.credential)
            {
                return Err(TransferError::AccountConflict);
            }
            if let Some(baseline) = &baseline {
                if &old != baseline {
                    return Err(TransferError::ConcurrentUpdate);
                }
            } else if !authoritative && old != envelope.credential {
                let identity = match provider {
                    TransferProvider::OpenAi => "account_id",
                    TransferProvider::Claude => "email",
                };
                if !old[identity].as_str().is_some_and(|s| !s.trim().is_empty()) {
                    return Err(TransferError::AccountConflict);
                }
                let (_, _, access, refresh) = cloud_keys(provider);
                if old[access] != envelope.credential[access]
                    || old[refresh] != envelope.credential[refresh]
                {
                    match (
                        cloud_expiry(provider, &old),
                        cloud_expiry(provider, &envelope.credential),
                    ) {
                        (Some(old), Some(new)) if new > old => {}
                        _ => return Err(TransferError::ConcurrentUpdate),
                    }
                }
            }
            if provider == TransferProvider::Claude {
                claude_transition = Some((
                    existing.clone(),
                    envelope.credential["refresh"]
                        .as_str()
                        .ok_or(TransferError::InvalidPayload)?
                        .to_owned(),
                    baseline.is_some(),
                ));
            }
            // Preserve unknown per-account fields too, updating only known fields.
            let object = existing
                .as_object_mut()
                .ok_or(TransferError::InvalidStore)?;
            let optional_fields: &[&str] = match provider {
                TransferProvider::OpenAi => &["id_token", "account_id", "email", "expires_at"],
                TransferProvider::Claude => &["email", "scopes", "subscription_type"],
            };
            for key in optional_fields {
                object.remove(*key);
            }
            if object
                .get("record_id")
                .and_then(serde_json::Value::as_str)
                .is_none()
            {
                object.insert("record_id".into(), uuid::Uuid::new_v4().to_string().into());
            }
            object.extend(
                envelope
                    .credential
                    .as_object()
                    .ok_or(TransferError::InvalidPayload)?
                    .clone(),
            );
        } else {
            if baseline.is_some() {
                return Err(TransferError::ConcurrentUpdate);
            }
            let mut account = envelope.credential;
            account["record_id"] = uuid::Uuid::new_v4().to_string().into();
            entries.push(account);
        }
        if let Some((previous, refresh, verified)) = claude_transition {
            crate::auth::claude::transfer_lineage(home, &mut store, &previous, &refresh, verified)
                .map_err(|_| TransferError::ConcurrentUpdate)?;
        }
        if provider == TransferProvider::Claude {
            crate::auth::claude::initialize_transfer_grants(home, &mut store)
                .map_err(|_| TransferError::ConcurrentUpdate)?;
        }
        if store.get(active).is_none() {
            // Only a new provider account set receives a default active account.
            // Existing nonempty sets without an explicit selection keep first-account semantics.
            if store[accounts].as_array().is_some_and(|a| a.len() == 1) {
                store[active] = serde_json::Value::String(label.to_owned());
            }
        }
        let output = serde_json::to_vec(&store).map_err(|_| TransferError::InvalidStore)?;
        if output.len() > MAX_STORE_BYTES {
            return Err(TransferError::TooLarge);
        }
        let current = match read_in(&directory, provider.store_name(), true) {
            Ok(bytes) => Some(bytes),
            Err(TransferError::Unavailable) => None,
            Err(error) => return Err(error),
        };
        if current != original {
            return Err(TransferError::ConcurrentUpdate);
        }
        jcode_sys::fchmod(&directory, 0o700).map_err(|_| TransferError::Io)?;
        publish_in(
            &directory,
            provider.store_name(),
            &output,
            original.is_some(),
        )?;
        crate::auth::AuthStatus::invalidate_cache();
        Ok(())
    }
}
