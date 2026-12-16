//! Purpose: Retain receiver account UUIDs across cloud renames without transferring secrets in metadata.
use super::*;

/// Never infer OAuth from a bare provider name: it may actually use an API key.
pub(super) fn oauth_selection(
    sess: &session::Session,
) -> Result<Option<(TransferProvider, Option<&str>)>> {
    let route = sess.route_api_method.as_deref().or_else(|| {
        sess.model
            .as_deref()
            .and_then(|model| model.split_once(':').map(|(route, _)| route))
    });
    let Some(route) = route else { return Ok(None) };
    let method = route.split('@').next().unwrap_or(route);
    let provider = match method {
        "openai-oauth" => TransferProvider::OpenAi,
        "claude-oauth" => TransferProvider::Claude,
        _ => return Ok(None),
    };
    let label = crate::provider::oauth_account_label(route);
    if route.contains('@') && label.is_none() {
        bail!("session has an invalid saved OAuth account route");
    }
    Ok(Some((provider, label)))
}

pub(super) fn session_credentials(
    sess: &session::Session,
) -> Result<Option<CloudCredentialTransfer>> {
    let Some((provider, label)) = oauth_selection(sess)? else {
        return Ok(None);
    };
    Ok(Some(transfer::export_cloud_account_at(
        &storage::jcode_dir()?,
        provider,
        label,
    )?))
}

pub(super) fn cloud_accounts() -> Result<Vec<CloudAccount>> {
    Ok(transfer::cloud_accounts_at(&storage::jcode_dir()?)?
        .into_iter()
        .map(|(provider, label)| CloudAccount { provider, label })
        .collect())
}

pub(super) fn transferred_accounts_path(session_id: &str) -> Result<PathBuf> {
    Ok(baseline_path(session_id)?.with_extension("accounts.json"))
}

pub(super) fn run_credentials(
    provider: crate::cli::provider_init::ProviderChoice,
    account: &str,
    export: bool,
    expected_pin: Option<&str>,
) -> Result<()> {
    let provider = provider.as_arg_value().parse::<TransferProvider>()?;
    if export {
        let payload = if let Some(expected) = expected_pin {
            let pin: crate::auth::AccountPin =
                serde_json::from_str(expected).context("invalid expected cloud account pin")?;
            anyhow::ensure!(
                pin.record_id.is_some(),
                "cloud credential return requires an immutable record ID"
            );
            crate::auth::account_pins::export_cloud_pin(provider, &pin)?.with_label(account)?
        } else {
            transfer::export_cloud_account_at(&storage::jcode_dir()?, provider, Some(account))?
        };
        std::io::stdout().write_all(payload.as_bytes())?;
        std::io::stdout().flush()?;
    } else {
        anyhow::ensure!(
            expected_pin.is_none(),
            "expected account pin is only supported for export"
        );
        let mut bytes = Vec::new();
        std::io::stdin()
            .take((transfer::MAX_TRANSFER_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        transfer::import_cloud_handoff_at(&storage::jcode_dir()?, provider, account, &bytes)?;
    }
    Ok(())
}

/// Receiver-local immutable IDs, never token material or authority imported from the archive.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct TransferredAccount {
    #[serde(flatten)]
    account: CloudAccount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record_id: Option<String>,
}
fn pin_for_account(account: &CloudAccount) -> Result<crate::auth::AccountPin> {
    match account.provider {
        TransferProvider::Claude => crate::auth::account_pins::claude_pin(&account.label),
        TransferProvider::OpenAi => crate::auth::account_pins::openai_pin(&account.label),
    }
}
/// Capture every transferred receiver record, including accounts not selected in this session.
pub(super) fn record_transferred_accounts(
    session_id: &str,
    accounts: &[CloudAccount],
) -> Result<()> {
    let records = accounts
        .iter()
        .map(|account| {
            Ok(TransferredAccount {
                account: account.clone(),
                record_id: pin_for_account(account)?.record_id,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    storage::write_json_secret(&transferred_accounts_path(session_id)?, &records)?;
    Ok(())
}
pub(super) fn transferred_accounts(session_id: &str) -> Result<Vec<TransferredAccount>> {
    let path = transferred_accounts_path(session_id)?;
    if path.exists() {
        read_json(&path)
    } else {
        Ok(Vec::new())
    }
}
pub(super) fn account_identities(records: &[TransferredAccount]) -> Vec<CloudAccount> {
    records
        .iter()
        .map(|record| record.account.clone())
        .collect()
}
pub(super) fn expected_pin(
    records: &[TransferredAccount],
    account: &CloudAccount,
) -> Result<Option<crate::auth::AccountPin>> {
    let matching = records
        .iter()
        .filter(|record| record.account == *account)
        .collect::<Vec<_>>();
    anyhow::ensure!(
        matching.len() <= 1,
        "ambiguous returned OAuth account identity"
    );
    Ok(matching
        .first()
        .and_then(|record| record.record_id.as_ref())
        .map(|id| crate::auth::AccountPin {
            label: account.label.clone(),
            identity: None,
            record_id: Some(id.clone()),
        }))
}
/// The exported transcript uses departure labels; the live cloud transcript is untouched.
pub(super) fn restore_departure_route(
    sess: &mut session::Session,
    records: &[TransferredAccount],
) -> Result<()> {
    let Some((provider, _)) = oauth_selection(sess)? else {
        return Ok(());
    };
    let Some(pin) = sess.account_pins.get_mut(provider.as_str()) else {
        return Ok(());
    };
    let Some(record) = records.iter().find(|record| {
        record.account.provider == provider
            && record.record_id.is_some()
            && record.record_id == pin.record_id
    }) else {
        return Ok(());
    };
    pin.label = record.account.label.clone();
    let route = record.account.route();
    sess.route_api_method = Some(route.clone());
    if let Some(model) = &mut sess.model
        && let Some((method, bare)) = model.split_once(':')
        && matches!(
            method.split('@').next(),
            Some("claude-oauth" | "openai-oauth")
        )
    {
        *model = format!("{route}:{bare}");
    }
    Ok(())
}
/// Replace foreign receiver pins only after the existing authorized label transfer succeeds.
pub(super) fn bind_local_session(
    sess: &mut session::Session,
    accounts: &[CloudAccount],
) -> Result<()> {
    let Some((provider, label)) = oauth_selection(sess)? else {
        return Ok(());
    };
    let Some(account) = accounts
        .iter()
        .find(|account| account.provider == provider && Some(account.label.as_str()) == label)
    else {
        return Ok(());
    };
    let pin = pin_for_account(account)?;
    sess.account_pins.insert(provider.as_str().into(), pin);
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "cloud_lineage_tests.rs"]
mod tests;
