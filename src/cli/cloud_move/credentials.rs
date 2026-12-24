// Purpose: Send the chosen accounts to the host and import the ones that come back.
// Invariants: A returned login replaces the local one only when the local login has not changed since the move.
// Outbound module/file tree:
// src/cli/cloud_move/credentials.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── src/cli/cloud_move.rs
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

use super::{CloudAccount, read_json};
use crate::auth::router_transfer;
use crate::auth::transfer::{self, CloudCredentialTransfer};
use crate::storage;

/// Only a hash of high-entropy credentials is retained locally, never another
/// token copy. It proves that the local login did not change while away.
#[derive(Serialize, Deserialize)]
pub(super) struct CloudAuthBaseline {
    pub(super) account: CloudAccount,
    pub(super) fingerprint: String,
}

pub(super) fn credential_fingerprint(payload: &CloudCredentialTransfer) -> String {
    format!("{:x}", Sha256::digest(payload.as_bytes()))
}

pub(super) fn baseline_path(session_id: &str) -> Result<PathBuf> {
    if session_id.is_empty()
        || session_id.starts_with('.')
        || !session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        bail!("invalid session ID for cloud credential baseline");
    }
    Ok(storage::jcode_dir()?
        .join("cloud_auth")
        .join(format!("{session_id}.json")))
}

pub(super) fn import_return_credentials(
    session_id: &str,
    account: &CloudAccount,
    bytes: &[u8],
) -> Result<()> {
    let home = storage::jcode_dir()?;
    let path = baseline_path(session_id)?;
    let baselines = if path.exists() {
        let value: serde_json::Value = read_json(&path)?;
        if value.is_array() {
            serde_json::from_value::<Vec<CloudAuthBaseline>>(value)?
        } else {
            vec![serde_json::from_value::<CloudAuthBaseline>(value)?]
        }
    } else {
        Vec::new()
    };
    for baseline in baselines {
        if baseline.account == *account {
            let local =
                transfer::export_cloud_account_at(&home, account.provider, Some(&account.label))?;
            if credential_fingerprint(&local) != baseline.fingerprint {
                // Allow an idempotent return, but never replace a credential
                // refreshed or re-authenticated locally while the session was away.
                if local.as_bytes() == bytes {
                    return Ok(());
                }
                bail!(
                    "the local OAuth account changed while this session was on the cloud; it was not overwritten"
                );
            }
            return transfer::import_cloud_return_at(
                &home,
                account.provider,
                &account.label,
                bytes,
                &local,
            )
            .map_err(Into::into);
        }
    }
    if path.exists() {
        bail!("the OAuth account was not part of this session's credential transfer");
    }
    transfer::import_cloud_at(&home, account.provider, &account.label, bytes).map_err(Into::into)
}

/// Router credential sources (API-key env files, non-pool OAuth stores and the
/// auto-switch order) that exist locally. See `auth::router_transfer`.
pub(super) fn export_router_credentials() -> Result<router_transfer::RouterBundle> {
    let config = crate::config::Config::load();
    let named: Vec<String> = config
        .providers
        .values()
        .filter_map(|profile| profile.env_file.clone())
        .collect();
    let names = router_transfer::env_file_names(named.iter().map(String::as_str));
    router_transfer::export_at(&storage::jcode_dir()?, &storage::app_config_dir()?, &names)
        .map_err(Into::into)
}

pub(super) fn run_router_credentials() -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take((router_transfer::MAX_BUNDLE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    router_transfer::import_at(&storage::jcode_dir()?, &storage::app_config_dir()?, &bytes)?;
    notify_daemon_auth_changed();
    Ok(())
}

/// Best effort: make an already-running daemon re-read every provider's
/// credentials. OpenAI/Claude OAuth stores are re-read per request, but API
/// keys and other providers are initialized when auth changes. No daemon means
/// the next start reads the new files anyway.
fn notify_daemon_auth_changed() {
    if std::thread::spawn(|| {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            match tokio::time::timeout(std::time::Duration::from_secs(3), async {
                let mut client = crate::server::Client::connect().await?;
                client.notify_auth_changed().await?;
                anyhow::Ok(())
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    crate::logging::debug(&format!("Daemon auth notification failed: {error:#}"))
                }
                Err(error) => {
                    crate::logging::debug(&format!("Daemon auth notification timed out: {error}"))
                }
            }
        });
    })
    .join()
    .is_err()
    {
        crate::logging::warn("Daemon auth notification thread panicked");
    }
}
