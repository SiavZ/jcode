// Purpose: Check enumeration, authoritative replacement, expired credential round trips and merge preservation.
// Invariants: Keep unrelated accounts, active selection and unknown fields and reject replacements with incompatible identity hints.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn cloud_enumerates_all_accounts_without_selecting_or_exporting_extra_fields() {
    let home = tempdir();
    assert!(cloud_accounts_at(home.path()).unwrap().is_empty());
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        for label in ["first", "second"] {
            import_cloud_at(
                home.path(),
                provider,
                label,
                &cloud_fixture(provider, label),
            )
            .unwrap();
        }
    }
    let accounts = cloud_accounts_at(home.path()).unwrap();
    assert_eq!(
        accounts,
        vec![
            (TransferProvider::OpenAi, "first".into()),
            (TransferProvider::OpenAi, "second".into()),
            (TransferProvider::Claude, "first".into()),
            (TransferProvider::Claude, "second".into()),
        ]
    );
    for (provider, label) in accounts {
        let exported = export_cloud_account_at(home.path(), provider, Some(&label)).unwrap();
        assert_eq!(exported.label(), label);
    }
    fs::write(home.path().join("auth.json"), b"not-json").unwrap();
    assert_eq!(
        cloud_accounts_at(home.path()),
        Err(TransferError::InvalidStore)
    );
}

#[test]
fn cloud_handoff_replaces_stale_rotated_copy_but_not_other_identity() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let home = tempdir();
        let original = cloud_fixture(provider, "chosen");
        import_cloud_at(home.path(), provider, "chosen", &original).unwrap();
        let (_, _, access, refresh) = cloud_keys(provider);
        let rotated = revised(
            &revised(&original, access, json!("rotated-access")),
            refresh,
            json!("rotated-refresh"),
        );
        // Expiry did not change, so an ordinary unproven merge is refused.
        assert_eq!(
            import_cloud_at(home.path(), provider, "chosen", &rotated),
            Err(TransferError::ConcurrentUpdate)
        );
        import_cloud_handoff_at(home.path(), provider, "chosen", &rotated).unwrap();
        let exported = export_cloud_account_at(home.path(), provider, Some("chosen")).unwrap();
        let value: Value = serde_json::from_slice(exported.as_bytes()).unwrap();
        assert_eq!(value["credential"][refresh], "rotated-refresh");
        let identity = if provider == TransferProvider::OpenAi {
            "account_id"
        } else {
            "email"
        };
        let conflicting = revised(&rotated, identity, json!("different-identity"));
        assert_eq!(
            import_cloud_handoff_at(home.path(), provider, "chosen", &conflicting),
            Err(TransferError::AccountConflict)
        );
    }
}

#[test]
fn cloud_handoff_accepts_destination_entry_missing_identity_hints() {
    // Older refreshes dropped `email` when the grant had no id_token, so a
    // cloud copy can lack hints the laptop still has. That must not block
    // the handoff, while a hint that is present and different still does.
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let home = tempdir();
        let full = cloud_fixture(provider, "chosen");
        let stripped = revised(
            &revised(&full, "email", Value::Null),
            "account_id",
            Value::Null,
        );
        import_cloud_handoff_at(home.path(), provider, "chosen", &stripped).unwrap();
        import_cloud_handoff_at(home.path(), provider, "chosen", &full).unwrap();
        let exported = export_cloud_account_at(home.path(), provider, Some("chosen")).unwrap();
        let value: Value = serde_json::from_slice(exported.as_bytes()).unwrap();
        let identity = if provider == TransferProvider::OpenAi {
            "account_id"
        } else {
            "email"
        };
        assert!(
            value["credential"][identity]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        let other = revised(&full, identity, json!("someone-else"));
        assert_eq!(
            import_cloud_handoff_at(home.path(), provider, "chosen", &other),
            Err(TransferError::AccountConflict)
        );
    }
}

#[test]
fn cloud_roundtrip_preserves_exact_label_and_expired_refreshable_account() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let local = tempdir();
        let remote = tempdir();
        let bytes = cloud_fixture(provider, "my original account");
        import_cloud_at(local.path(), provider, "my original account", &bytes).unwrap();
        let before = fs::read(local.path().join(provider.store_name())).unwrap();
        let metadata = fs::metadata(local.path().join(provider.store_name())).unwrap();
        let exported = export_cloud_account_at(local.path(), provider, None).unwrap();
        assert_eq!(exported.label(), "my original account");
        assert_eq!(exported.provider(), provider);
        assert!(export_cloud_account_at(local.path(), provider, Some("missing")).is_err());
        import_cloud_at(
            remote.path(),
            provider,
            exported.label(),
            exported.as_bytes(),
        )
        .unwrap();
        let returned =
            export_cloud_account_at(remote.path(), provider, Some(exported.label())).unwrap();
        assert!(exported.as_bytes() == returned.as_bytes());
        assert_eq!(
            fs::read(local.path().join(provider.store_name())).unwrap(),
            before
        );
        assert_eq!(
            fs::metadata(local.path().join(provider.store_name()))
                .unwrap()
                .mtime_nsec(),
            metadata.mtime_nsec()
        );
        assert_eq!(
            fs::metadata(remote.path().join(provider.store_name()))
                .unwrap()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(fs::metadata(remote.path()).unwrap().mode() & 0o777, 0o700);
        assert!(matches!(
            export_at(local.path(), provider),
            Err(TransferError::Expired)
        ));
    }
}

#[test]
fn cloud_merge_preserves_unrelated_accounts_fields_and_active_selection() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        for active_value in [json!("second"), Value::Null] {
            let home = tempdir();
            let source_bytes = source(home.path(), provider);
            let selected = export_cloud_account_at(home.path(), provider, None).unwrap();
            assert_eq!(selected.label(), "second");
            assert_eq!(
                export_cloud_account_at(home.path(), provider, Some("first"))
                    .unwrap()
                    .label(),
                "first"
            );
            let envelope: Value = serde_json::from_slice(selected.as_bytes()).unwrap();
            assert!(envelope.get("unrelated").is_none());
            assert!(
                !std::str::from_utf8(selected.as_bytes())
                    .unwrap()
                    .contains("not-selected-refresh")
            );
            fs::set_permissions(
                home.path().join(provider.store_name()),
                fs::Permissions::from_mode(0o600),
            )
            .unwrap();
            let mut old: Value = serde_json::from_slice(&source_bytes).unwrap();
            let (accounts, active, _, _) = cloud_keys(provider);
            old[active] = active_value.clone();
            fs::write(
                home.path().join(provider.store_name()),
                serde_json::to_vec(&old).unwrap(),
            )
            .unwrap();
            import_cloud_at(
                home.path(),
                provider,
                "third",
                &cloud_fixture(provider, "third"),
            )
            .unwrap();
            let current: Value =
                serde_json::from_slice(&fs::read(home.path().join(provider.store_name())).unwrap())
                    .unwrap();
            assert_eq!(current[active], active_value);
            assert_eq!(current[accounts][0], old[accounts][0]);
            assert_eq!(current[accounts][1], old[accounts][1]);
            assert_eq!(current["unrelated"], old["unrelated"]);
        }
    }
}
