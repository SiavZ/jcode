// Purpose: Exercise return lineage, identity-less departures, concurrent imports and unsafe stores.
// Invariants: Refuse stale or malformed returns without mutation and retain unrelated concurrent writes.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn cloud_refresh_requires_same_identity_and_preserves_unknown_account_fields() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let home = tempdir();
        let bytes = cloud_fixture(provider, "selected");
        import_cloud_at(home.path(), provider, "selected", &bytes).unwrap();
        let path = home.path().join(provider.store_name());
        let (accounts, _, _, refresh) = cloud_keys(provider);
        let mut store: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        store[accounts][0]["future_field"] = json!({"keep": true});
        fs::write(&path, serde_json::to_vec(&store).unwrap()).unwrap();
        let changed = revised(&bytes, refresh, json!("synthetic-rotated"));
        assert_eq!(
            import_cloud_at(home.path(), provider, "selected", &changed),
            Err(TransferError::ConcurrentUpdate)
        );
        let expiry = if provider == TransferProvider::OpenAi {
            "expires_at"
        } else {
            "expires"
        };
        let changed = revised(&changed, expiry, json!(2));
        import_cloud_at(home.path(), provider, "selected", &changed).unwrap();
        assert_eq!(
            import_cloud_at(home.path(), provider, "selected", &bytes),
            Err(TransferError::ConcurrentUpdate)
        );
        let current: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(current[accounts][0][refresh], "synthetic-rotated");
        assert_eq!(
            current[accounts][0]["future_field"],
            store[accounts][0]["future_field"]
        );
        let identity = if provider == TransferProvider::OpenAi {
            "account_id"
        } else {
            "email"
        };
        let different = revised(&changed, identity, json!("different-identity"));
        let before = fs::read(&path).unwrap();
        assert_eq!(
            import_cloud_at(home.path(), provider, "selected", &different),
            Err(TransferError::AccountConflict)
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn cloud_identityless_return_requires_original_departure_and_no_intervening_update() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let home = tempdir();
        let identity = if provider == TransferProvider::OpenAi {
            "account_id"
        } else {
            "email"
        };
        let bytes = revised(&cloud_fixture(provider, "selected"), identity, Value::Null);
        import_cloud_at(home.path(), provider, "selected", &bytes).unwrap();
        let departure = export_cloud_account_at(home.path(), provider, None).unwrap();
        let (_, _, _, refresh) = cloud_keys(provider);
        let changed = revised(&bytes, refresh, json!("synthetic-rotated"));
        assert_eq!(
            import_cloud_at(home.path(), provider, "selected", &changed),
            Err(TransferError::AccountConflict)
        );
        import_cloud_return_at(home.path(), provider, "selected", &changed, &departure).unwrap();
        let newer = revised(&bytes, refresh, json!("synthetic-newer"));
        let before = fs::read(home.path().join(provider.store_name())).unwrap();
        assert_eq!(
            import_cloud_return_at(home.path(), provider, "selected", &newer, &departure),
            Err(TransferError::ConcurrentUpdate)
        );
        assert_eq!(
            fs::read(home.path().join(provider.store_name())).unwrap(),
            before
        );
        let switched = revised(&newer, identity, json!("different-identity"));
        assert_eq!(
            import_cloud_return_at(home.path(), provider, "selected", &switched, &departure),
            Err(TransferError::AccountConflict)
        );
    }
}

#[test]
fn cloud_validation_is_bounded_and_does_not_modify_existing_store() {
    let provider = TransferProvider::OpenAi;
    let home = tempdir();
    let valid = cloud_fixture(provider, "chosen");
    import_cloud_at(home.path(), provider, "chosen", &valid).unwrap();
    let before = fs::read(home.path().join(provider.store_name())).unwrap();
    assert_eq!(
        import_cloud_at(home.path(), provider, "other", &valid),
        Err(TransferError::LabelMismatch)
    );
    assert_eq!(
        import_cloud_at(home.path(), TransferProvider::Claude, "chosen", &valid),
        Err(TransferError::ProviderMismatch)
    );
    assert_eq!(
        import_cloud_at(
            home.path(),
            provider,
            "chosen",
            &vec![b' '; MAX_TRANSFER_BYTES + 1]
        ),
        Err(TransferError::TooLarge)
    );
    assert_eq!(
        import_cloud_at(
            home.path(),
            provider,
            "chosen",
            &revised(&valid, "refresh_token", json!(" "))
        ),
        Err(TransferError::InvalidPayload)
    );
    assert_eq!(
        import_cloud_at(
            home.path(),
            provider,
            "chosen",
            &revised(&valid, "label", json!("other"))
        ),
        Err(TransferError::LabelMismatch)
    );
    let mut version: Value = serde_json::from_slice(&valid).unwrap();
    version["version"] = json!(1);
    assert_eq!(
        import_cloud_at(
            home.path(),
            provider,
            "chosen",
            &serde_json::to_vec(&version).unwrap()
        ),
        Err(TransferError::UnsupportedVersion)
    );
    assert_eq!(
        fs::read(home.path().join(provider.store_name())).unwrap(),
        before
    );
}

#[test]
fn cloud_rejects_unsafe_files_and_ancestors_without_touching_targets() {
    let provider = TransferProvider::Claude;
    let bytes = cloud_fixture(provider, "chosen");
    let target = tempdir();
    import_cloud_at(target.path(), provider, "chosen", &bytes).unwrap();
    let before = fs::read(target.path().join(provider.store_name())).unwrap();
    fs::set_permissions(
        target.path().join(provider.store_name()),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert_eq!(
        import_cloud_at(target.path(), provider, "chosen", &bytes),
        Err(TransferError::UnsafePath)
    );
    fs::set_permissions(
        target.path().join(provider.store_name()),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    for hardlink in [false, true] {
        let home = tempdir();
        let path = home.path().join(provider.store_name());
        if hardlink {
            fs::hard_link(target.path().join(provider.store_name()), &path).unwrap();
        } else {
            symlink(target.path().join(provider.store_name()), &path).unwrap();
        }
        assert!(import_cloud_at(home.path(), provider, "chosen", &bytes).is_err());
        assert!(export_cloud_account_at(home.path(), provider, None).is_err());
    }
    let parent = tempdir();
    symlink(target.path(), parent.path().join("linked")).unwrap();
    assert!(import_cloud_at(&parent.path().join("linked"), provider, "chosen", &bytes).is_err());
    assert!(export_cloud_account_at(&parent.path().join("linked"), provider, None).is_err());
    assert_eq!(
        fs::read(target.path().join(provider.store_name())).unwrap(),
        before
    );
    let untouched = tempdir();
    fs::write(untouched.path().join("sentinel"), b"unchanged").unwrap();
    symlink(untouched.path(), parent.path().join("fresh-link")).unwrap();
    assert!(
        import_cloud_at(
            &parent.path().join("fresh-link"),
            provider,
            "chosen",
            &bytes
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(untouched.path()).unwrap().count(), 1);
    assert_eq!(
        fs::read(untouched.path().join("sentinel")).unwrap(),
        b"unchanged"
    );
}

#[test]
fn cloud_concurrent_imports_do_not_lose_unrelated_accounts() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let home = tempdir();
        let barrier = Arc::new(Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let home = home.path().to_owned();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let label = format!("synthetic-{i}");
                    barrier.wait();
                    import_cloud_at(&home, provider, &label, &cloud_fixture(provider, &label))
                        .unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let store: Value =
            serde_json::from_slice(&fs::read(home.path().join(provider.store_name())).unwrap())
                .unwrap();
        assert_eq!(store[cloud_keys(provider).0].as_array().unwrap().len(), 8);
    }
}

#[test]
fn cloud_rejects_unlabeled_legacy_and_duplicate_labels() {
    let home = tempdir();
    let path = home.path().join("auth.json");
    let legacy = br#"{"anthropic":{"access":"synthetic","refresh":"synthetic","expires":1}}"#;
    fs::write(&path, legacy).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        export_cloud_account_at(home.path(), TransferProvider::Claude, None),
        Err(TransferError::Unavailable)
    ));
    assert_eq!(
        import_cloud_at(
            home.path(),
            TransferProvider::Claude,
            "chosen",
            &cloud_fixture(TransferProvider::Claude, "chosen")
        ),
        Err(TransferError::InvalidStore)
    );
    assert_eq!(fs::read(&path).unwrap(), legacy);
    let mut duplicated: Value =
        serde_json::from_slice(&source(home.path(), TransferProvider::Claude)).unwrap();
    duplicated["anthropic_accounts"][1]["label"] = json!("first");
    fs::write(&path, serde_json::to_vec(&duplicated).unwrap()).unwrap();
    assert!(matches!(
        export_cloud_account_at(home.path(), TransferProvider::Claude, Some("first")),
        Err(TransferError::InvalidStore)
    ));
}
