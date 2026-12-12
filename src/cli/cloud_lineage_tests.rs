//! Purpose: Preserve receiver UUID lineage for selected and unselected cloud accounts through rename, rotation and removal.
use super::*;
use serde_json::{Value, json};

fn store(
    home: &Path,
    provider: TransferProvider,
    label: &str,
    id: &str,
    token: &str,
) -> Result<()> {
    let (path, accounts, active, account) = match provider {
        TransferProvider::Claude => (
            "auth.json",
            "anthropic_accounts",
            "active_anthropic_account",
            json!({"label":label,"record_id":id,"access":token,"refresh":"refresh-original","expires":4_102_444_800_000_i64,"email":"cloud@example.invalid"}),
        ),
        TransferProvider::OpenAi => (
            "openai-auth.json",
            "openai_accounts",
            "active_openai_account",
            json!({"label":label,"record_id":id,"access_token":token,"refresh_token":"refresh-original","expires_at":4_102_444_800_000_i64,"account_id":"workspace-cloud","email":"cloud@example.invalid"}),
        ),
    };
    storage::write_json_secret(
        &home.join(path),
        &json!({(accounts):[account],(active):label}),
    )?;
    // Establish the provider's normal private metadata before byte-preservation checks.
    match provider {
        TransferProvider::Claude => {
            crate::auth::claude::list_accounts()?;
        }
        TransferProvider::OpenAi => {
            crate::auth::codex::list_accounts()?;
        }
    }
    Ok(())
}

#[test]
fn every_transferred_account_retains_receiver_uuid_through_rename_and_rotation() -> Result<()> {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    // Secure cloud export rejects symlinked ancestors, including macOS /var.
    crate::env::set_var("JCODE_HOME", std::fs::canonicalize(home.root())?);
    for provider in [TransferProvider::Claude, TransferProvider::OpenAi] {
        let original = CloudAccount {
            provider,
            label: format!("{}-fox", provider.as_str()),
        };
        let renamed = format!("{}-otter", provider.as_str());
        let id = uuid::Uuid::new_v4().to_string();
        store(
            home.root(),
            provider,
            &original.label,
            &id,
            "original-access",
        )?;
        // No session pin is involved: an unselected transferred account needs lineage too.
        record_transferred_accounts("session_cloud_lineage", std::slice::from_ref(&original))?;
        let records = transferred_accounts("session_cloud_lineage")?;
        let pin = expected_pin(&records, &original)?.context("receiver record ID")?;
        assert_eq!(pin.record_id.as_deref(), Some(id.as_str()));
        let metadata =
            std::fs::read_to_string(transferred_accounts_path("session_cloud_lineage")?)?;
        assert!(!metadata.contains("original-access") && !metadata.contains("refresh-original"));
        store(home.root(), provider, &renamed, &id, "rotated-access")?;
        let payload = crate::auth::account_pins::export_cloud_pin(provider, &pin)?
            .with_label(&original.label)?;
        assert_eq!(payload.label(), original.label);
        let envelope: Value = serde_json::from_slice(payload.as_bytes())?;
        assert_eq!(envelope["credential"]["label"], original.label);
        let access = if provider == TransferProvider::Claude {
            "access"
        } else {
            "access_token"
        };
        assert_eq!(envelope["credential"][access], "rotated-access");
        assert!(envelope["credential"].get("record_id").is_none());
        assert!(
            crate::auth::account_pins::export_cloud_pin(provider, &pin)?
                .with_label("bad\nlabel")
                .is_err()
        );
        let path = home.root().join(if provider == TransferProvider::Claude {
            "auth.json"
        } else {
            "openai-auth.json"
        });
        let before = std::fs::read(&path)?;
        let replacement_id = uuid::Uuid::new_v4().to_string();
        store(
            home.root(),
            provider,
            &original.label,
            &replacement_id,
            "replacement-access",
        )?;
        let replacement = std::fs::read(&path)?;
        assert!(
            crate::auth::account_pins::export_cloud_pin(provider, &pin).is_err(),
            "reused departure label must not export a replacement record"
        );
        assert_eq!(std::fs::read(&path)?, replacement);
        std::fs::write(&path, before)?;
        let records = vec![TransferredAccount {
            account: original.clone(),
            record_id: Some(id),
        }];
        let mut sess = session::Session::create(None, None);
        sess.route_api_method = Some(format!(
            "{}@{}",
            if provider == TransferProvider::Claude {
                "claude-oauth"
            } else {
                "openai-oauth"
            },
            renamed
        ));
        sess.model = Some(format!(
            "{}:future-model",
            sess.route_api_method.as_deref().unwrap()
        ));
        let mut selected = pin.clone();
        selected.label = renamed;
        sess.account_pins.insert(provider.as_str().into(), selected);
        restore_departure_route(&mut sess, &records)?;
        assert_eq!(
            sess.route_api_method.as_deref(),
            Some(original.route().as_str())
        );
        assert_eq!(sess.account_pins[provider.as_str()].label, original.label);
    }
    Ok(())
}

#[test]
fn legacy_identity_sidecars_remain_readable_without_inventing_uuid_authority() -> Result<()> {
    let records: Vec<TransferredAccount> =
        serde_json::from_value(json!([{"provider":"openai","label":"openai-fox"}]))?;
    let account = CloudAccount {
        provider: TransferProvider::OpenAi,
        label: "openai-fox".into(),
    };
    assert!(expected_pin(&records, &account)?.is_none());
    assert_eq!(account_identities(&records), vec![account.clone()]);
    let duplicate = vec![records[0].clone(), records[0].clone()];
    assert!(expected_pin(&duplicate, &account).is_err());
    Ok(())
}
