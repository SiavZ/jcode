//! Purpose: Regress saved Claude source authority and refresh continuity.
use super::*;
use crate::auth::{account_pins, claude, claude::jcode_path};

fn fixture() -> (crate::auth::test_sandbox::AuthTestSandbox, AccountPin) {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let label = claude::upsert_account(claude::AnthropicAccount {
        record_id: None,
        label: "local".into(),
        access: "private-source-access".into(),
        refresh: "private-source-refresh".into(),
        expires: i64::MAX,
        email: Some("local@example.invalid".into()),
        subscription_type: Some("max".into()),
        scopes: vec![],
    })
    .unwrap();
    let pin = account_pins::claude_pin(&label).unwrap();
    save(
        &claude::load_auth_file().unwrap(),
        &Bindings::from([("a".repeat(64), pin.clone())]),
    )
    .unwrap();
    (home, pin)
}

#[test]
fn local_read_hydrates_proofs_but_generic_serde_and_forged_writes_do_not_transfer_them() {
    let (_home, pin) = fixture();
    let local = claude::load_auth_file().unwrap();
    assert_eq!(
        local.source_bindings.values().next().unwrap().record_id,
        pin.record_id
    );
    let public = serde_json::to_value(&local).unwrap();
    assert!(public.get(FIELD).is_none());
    let mut inbound = public;
    inbound[FIELD] = serde_json::json!({"forged":"not even a pin"});
    let mut generic: JcodeAuthFile = serde_json::from_value(inbound).unwrap();
    assert!(generic.source_bindings.is_empty());
    generic.source_bindings.insert("b".repeat(64), pin);
    claude::save_auth_file(&generic).unwrap();
    let restarted = claude::load_auth_file().unwrap();
    assert_eq!(restarted.source_bindings.len(), 1);
    assert!(restarted.source_bindings.contains_key(&"a".repeat(64)));
}

#[test]
fn local_mutators_keep_bindings_and_retire_removed_or_replaced_records() {
    for mutation in [
        "rename", "tokens", "profile", "select", "upsert", "remove", "clear", "replace",
    ] {
        let (_home, pin) = fixture();
        let stale = claude::load_auth_file().unwrap();
        match mutation {
            "rename" => {
                claude::rename_account(&pin.label, "claude-renamed").unwrap();
            }
            "tokens" => {
                claude::update_account_tokens(&pin.label, "new-access", "new-refresh", i64::MAX)
                    .unwrap()
            }
            "profile" => claude::update_account_profile_metadata(
                &pin.label,
                Some("local@example.invalid".into()),
                Some("pro".into()),
            )
            .unwrap(),
            "select" => claude::set_active_account(&pin.label).unwrap(),
            "upsert" => {
                claude::upsert_account(stale.anthropic_accounts[0].clone()).unwrap();
            }
            "clear" => {
                claude::clear_accounts().unwrap();
            }
            "remove" | "replace" => {
                claude::remove_account(&pin.label).unwrap();
                if mutation == "replace" {
                    let mut replacement = stale.anthropic_accounts[0].clone();
                    replacement.record_id = None;
                    let label = claude::upsert_account(replacement).unwrap();
                    assert_ne!(
                        account_pins::claude_pin(&label).unwrap().record_id,
                        pin.record_id
                    );
                }
            }
            _ => unreachable!(),
        }
        let restarted = claude::load_auth_file().unwrap();
        assert_eq!(
            restarted
                .source_bindings
                .get(&"a".repeat(64))
                .unwrap()
                .record_id,
            pin.record_id
        );
        if ["remove", "clear", "replace"].contains(&mutation) {
            assert!(account_pins::load_claude(&pin).is_err());
            let before = std::fs::read(jcode_path().unwrap()).unwrap();
            assert!(
                claude::save_auth_file(&stale).is_err(),
                "stale snapshot revived {mutation}"
            );
            assert_eq!(std::fs::read(jcode_path().unwrap()).unwrap(), before);
        } else {
            assert!(account_pins::load_claude(&pin).is_ok(), "{mutation}");
        }
    }
}

#[test]
fn malformed_local_proof_state_blocks_reads_writes_and_exports() {
    use crate::auth::transfer::{self, TransferProvider};
    let (_home, _) = fixture();
    let local = claude::load_auth_file().unwrap();
    let mut value = serde_json::to_value(&local).unwrap();
    for malformed in [
        serde_json::json!(null),
        serde_json::json!([]),
        serde_json::json!({"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa":"private-sensitive-marker"}),
        serde_json::json!({"bad-key":{}}),
        serde_json::json!({"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa":{"label":"claude-otter","identity":"x","record_id":null}}),
    ] {
        value[FIELD] = malformed;
        crate::storage::write_json_secret(&jcode_path().unwrap(), &value).unwrap();
        let before = std::fs::read(jcode_path().unwrap()).unwrap();
        let error = claude::load_auth_file().unwrap_err().to_string();
        assert!(!error.contains("private-sensitive-marker"));
        assert!(claude::save_auth_file(&local).is_err());
        assert!(transfer::export_local(TransferProvider::Claude).is_err());
        assert!(
            transfer::export_cloud_local(
                TransferProvider::Claude,
                Some(&local.anthropic_accounts[0].label)
            )
            .is_err()
        );
        assert_eq!(std::fs::read(jcode_path().unwrap()).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn transfers_exclude_private_proofs_and_cloud_writes_preserve_local_retirement() {
    use crate::auth::transfer::{self, TransferProvider};
    let (home, pin) = fixture();
    let canonical_home = std::fs::canonicalize(home.root()).unwrap();
    crate::env::set_var("JCODE_HOME", &canonical_home);
    let before = claude::load_auth_file().unwrap().source_bindings;
    let public = transfer::export_local(TransferProvider::Claude).unwrap();
    let cloud = transfer::export_cloud_local(TransferProvider::Claude, Some(&pin.label)).unwrap();
    for payload in [public.as_bytes(), cloud.as_bytes()] {
        let text = std::str::from_utf8(payload).unwrap();
        assert!(!text.contains(FIELD));
        assert!(!text.contains(&"a".repeat(64)));
        assert!(!text.contains(pin.record_id.as_deref().unwrap()));
    }
    let remote = tempfile::tempdir().unwrap();
    let remote_home = std::fs::canonicalize(remote.path()).unwrap();
    transfer::import_at(&remote_home, TransferProvider::Claude, public.as_bytes()).unwrap();
    let imported: Value = crate::storage::read_json(&remote.path().join("auth.json")).unwrap();
    assert!(bindings(&imported).unwrap().is_empty());
    let mut incoming: Value = serde_json::from_slice(cloud.as_bytes()).unwrap();
    incoming["credential"][FIELD] = serde_json::json!({"forged":"ignored"});
    incoming["credential"]["record_id"] = serde_json::json!(uuid::Uuid::new_v4().to_string());
    transfer::import_cloud_handoff_at(
        &canonical_home,
        TransferProvider::Claude,
        &pin.label,
        &serde_json::to_vec(&incoming).unwrap(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&claude::load_auth_file().unwrap().source_bindings).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    assert_eq!(
        account_pins::claude_pin(&pin.label).unwrap().record_id,
        pin.record_id
    );
    let captured = match claude::source_for_pin(&pin).unwrap() {
        claude::ClaudeRefreshSource::Saved(saved) => saved,
        _ => panic!("expected a saved grant"),
    };
    // Equal profile hints are not a grant lineage proof for a cloud replacement.
    incoming["credential"]["access"] = "replacement-access".into();
    incoming["credential"]["refresh"] = "replacement-refresh".into();
    transfer::import_cloud_handoff_at(
        &canonical_home,
        TransferProvider::Claude,
        &pin.label,
        &serde_json::to_vec(&incoming).unwrap(),
    )
    .unwrap();
    let restarted = claude::load_auth_file().unwrap();
    assert_eq!(
        serde_json::to_value(&restarted.source_bindings).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    assert!(captured.reload().is_err());
    assert_eq!(
        account_pins::load_claude(&pin).unwrap().0.access_token,
        "replacement-access"
    );
    assert_eq!(
        account_pins::claude_pin(&pin.label).unwrap().record_id,
        pin.record_id
    );
}

#[cfg(unix)]
#[test]
fn cloud_rows_never_transfer_record_uuid_and_existing_window_pins_survive_updates() {
    use crate::auth::{
        codex,
        transfer::{self, TransferProvider},
    };
    for provider in [TransferProvider::Claude, TransferProvider::OpenAi] {
        let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let home = std::fs::canonicalize(sandbox.root()).unwrap();
        crate::env::set_var("JCODE_HOME", &home);
        let label = match provider {
            TransferProvider::Claude => claude::upsert_account(claude::AnthropicAccount {
                record_id: None,
                label: "cloud".into(),
                access: "cloud-original-access".into(),
                refresh: "cloud-original-refresh".into(),
                expires: i64::MAX,
                email: Some("cloud@example.invalid".into()),
                subscription_type: None,
                scopes: vec![],
            })
            .unwrap(),
            TransferProvider::OpenAi => codex::upsert_account(codex::OpenAiAccount {
                record_id: None,
                label: "cloud".into(),
                access_token: "cloud-original-access".into(),
                refresh_token: "cloud-original-refresh".into(),
                expires_at: Some(i64::MAX),
                id_token: None,
                account_id: Some("cloud-workspace".into()),
                email: Some("cloud@example.invalid".into()),
            })
            .unwrap(),
        };
        let pin = match provider {
            TransferProvider::Claude => claude::pin_for_label(&label).unwrap(),
            TransferProvider::OpenAi => codex::pin_for_label(&label).unwrap(),
        };
        let payload = transfer::export_cloud_account_at(&home, provider, Some(&label)).unwrap();
        let text = std::str::from_utf8(payload.as_bytes()).unwrap();
        assert!(!text.contains("record_id"));
        assert!(!text.contains(pin.record_id.as_deref().unwrap()));
        let mut incoming: Value = serde_json::from_slice(payload.as_bytes()).unwrap();
        let foreign = uuid::Uuid::new_v4().to_string();
        incoming["credential"]["record_id"] = foreign.clone().into();
        let (access, refresh, rows, file) = match provider {
            TransferProvider::Claude => ("access", "refresh", "anthropic_accounts", "auth.json"),
            TransferProvider::OpenAi => (
                "access_token",
                "refresh_token",
                "openai_accounts",
                "openai-auth.json",
            ),
        };
        incoming["credential"][access] = "cloud-updated-access".into();
        incoming["credential"][refresh] = "cloud-updated-refresh".into();
        let bytes = serde_json::to_vec(&incoming).unwrap();
        transfer::import_cloud_handoff_at(&home, provider, &label, &bytes).unwrap();
        let selected = match provider {
            TransferProvider::Claude => account_pins::load_claude(&pin).unwrap().0.access_token,
            TransferProvider::OpenAi => account_pins::load_openai(&pin).unwrap().0.access_token,
        };
        assert_eq!(selected, "cloud-updated-access");
        let stored: Value = crate::storage::read_json(&home.join(file)).unwrap();
        assert_eq!(
            stored[rows][0]["record_id"].as_str(),
            pin.record_id.as_deref()
        );
        let target = tempfile::tempdir().unwrap();
        let target_home = std::fs::canonicalize(target.path()).unwrap();
        transfer::import_cloud_handoff_at(&target_home, provider, &label, &bytes).unwrap();
        let created: Value = crate::storage::read_json(&target_home.join(file)).unwrap();
        let fresh = created[rows][0]["record_id"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(fresh).is_ok());
        assert_ne!(fresh, foreign);
        assert_ne!(Some(fresh), pin.record_id.as_deref());
        assert_eq!(created[rows][0][access], "cloud-updated-access");
        if provider == TransferProvider::Claude {
            assert!(
                super::super::saved_grants::read(&created, &target_home)
                    .unwrap()
                    .is_some()
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn unverified_cloud_update_retires_external_grant_without_retargeting_its_window_uuid() {
    use crate::auth::transfer::{self, TransferProvider};
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let home = std::fs::canonicalize(sandbox.root()).unwrap();
    crate::env::set_var("JCODE_HOME", &home);
    let config = home.join("native");
    std::fs::create_dir(&config).unwrap();
    crate::env::set_var("CLAUDE_CONFIG_DIR", &config);
    let path = config.join(".credentials.json");
    crate::storage::write_json_secret(&path, &serde_json::json!({"claudeAiOauth": {
        "accessToken":"approved-cloud-access", "refreshToken":"approved-cloud-refresh", "expiresAt":i64::MAX
    }})).unwrap();
    crate::config::Config::allow_external_auth_source_for_path(
        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &path,
    )
    .unwrap();
    let credentials = claude::load_claude_code_credentials().unwrap();
    let label = claude::import_native_credentials_into_account_from(credentials).unwrap();
    let pin = claude::pin_for_label(&label).unwrap();
    let (_, source) = claude::load_credentials_with_source().unwrap();
    let claude::ClaudeRefreshSource::External(source) = source else {
        panic!("expected external proof");
    };
    let payload =
        transfer::export_cloud_account_at(&home, TransferProvider::Claude, Some(&label)).unwrap();
    let mut incoming: Value = serde_json::from_slice(payload.as_bytes()).unwrap();
    incoming["credential"]["access"] = "new-cloud-access".into();
    incoming["credential"]["refresh"] = "new-cloud-refresh".into();
    incoming["credential"]["record_id"] = uuid::Uuid::new_v4().to_string().into();
    transfer::import_cloud_handoff_at(
        &home,
        TransferProvider::Claude,
        &label,
        &serde_json::to_vec(&incoming).unwrap(),
    )
    .unwrap();
    assert_eq!(
        account_pins::load_claude(&pin).unwrap().0.access_token,
        "new-cloud-access"
    );
    assert_eq!(
        claude::pin_for_label(&label).unwrap().record_id,
        pin.record_id
    );
    assert!(source.reload().is_err());
    assert!(
        claude::load_credentials_with_source().is_err(),
        "fresh loading must not revive the explicitly retired external grant"
    );
}

thread_local! {
    static OTHER_HOME: std::cell::RefCell<std::path::PathBuf> = Default::default();
}

fn move_jcode_home(phase: Phase) -> Result<()> {
    if phase == Phase::BeforePrimaryWrite {
        OTHER_HOME.with(|other| crate::env::set_var("JCODE_HOME", other.borrow().as_path()));
    }
    Ok(())
}

/// Tests swap JCODE_HOME process-wide; a load's migration saves must still land
/// in the home it read, or a fixture overwrites another home's saved accounts.
#[test]
fn load_migration_saves_stay_in_the_home_that_was_read() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let other = tempfile::tempdir().unwrap();
    std::fs::write(
        home.root().join("auth.json"),
        serde_json::json!({
            "anthropic_accounts": [{"label": "fixture", "access": "a", "refresh": "r", "expires": i64::MAX}],
            "active_anthropic_account": "fixture",
        })
        .to_string(),
    )
    .unwrap();
    OTHER_HOME.with(|slot| *slot.borrow_mut() = other.path().to_path_buf());
    let _hook = TestHook::set(move_jcode_home);

    let loaded = claude::load_auth_file().unwrap();

    assert!(!other.path().join("auth.json").exists());
    assert!(loaded.saved_grants.is_some());
    let written: Value =
        serde_json::from_slice(&std::fs::read(home.root().join("auth.json")).unwrap()).unwrap();
    assert!(written["anthropic_accounts"][0]["record_id"].is_string());
}
