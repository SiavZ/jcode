// Purpose: Exercise account selection, expiry validation, destination safety and concurrent local imports.
// Invariants: Leave source credentials unchanged, reject malformed or unsafe writes and require exactly one racing importer to succeed.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/tests/local.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── external: base64 [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn round_trip_only_active_account_leaves_source_and_other_stores_unchanged() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let local = tempdir();
        let remote = tempdir();
        let home = remote.path().join("jcode");
        fs::create_dir(&home).unwrap();
        let original = source(local.path(), provider);
        let path = local.path().join(provider.store_name());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let before = fs::metadata(&path).unwrap();
        let other = match provider {
            TransferProvider::OpenAi => "auth.json",
            TransferProvider::Claude => "openai-auth.json",
        };
        for name in [other, "config.toml", "openai.env", "anthropic.env"] {
            fs::write(home.join(name), b"unrelated sentinel").unwrap();
        }
        let payload = export_at(local.path(), provider).unwrap();
        let text = std::str::from_utf8(payload.as_bytes()).unwrap();
        assert!(text.contains("selected-refresh"));
        for excluded in ["not-selected", "not-copied", "do-not-copy", "second"] {
            assert!(!text.contains(excluded));
        }
        import_at(&home, provider, payload.as_bytes()).unwrap();
        let imported = export_at(&home, provider).unwrap();
        assert!(payload.as_bytes() == imported.as_bytes());
        assert!(fs::read(&path).unwrap() == original);
        let after = fs::metadata(&path).unwrap();
        assert_eq!(before.mode(), after.mode());
        assert_eq!(before.mtime(), after.mtime());
        assert_eq!(before.mtime_nsec(), after.mtime_nsec());
        assert_eq!(fs::metadata(&home).unwrap().mode() & 0o777, 0o700);
        assert_eq!(
            fs::metadata(home.join(provider.store_name()))
                .unwrap()
                .mode()
                & 0o777,
            0o600
        );
        for name in [other, "config.toml", "openai.env", "anthropic.env"] {
            assert!(fs::read(home.join(name)).unwrap() == b"unrelated sentinel");
        }
        let installed = fs::read(home.join(provider.store_name())).unwrap();
        assert_eq!(
            import_at(&home, provider, payload.as_bytes()),
            Err(TransferError::ExistingStore)
        );
        assert!(fs::read(home.join(provider.store_name())).unwrap() == installed);
    }
}

#[test]
fn explicit_selection_is_respected_and_missing_selection_never_falls_back() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let local = tempdir();
        source(local.path(), provider);
        let chosen = export_account_at(local.path(), provider, Some("first")).unwrap();
        assert!(
            std::str::from_utf8(chosen.as_bytes())
                .unwrap()
                .contains("not-selected-refresh")
        );
        assert!(matches!(
            export_account_at(local.path(), provider, Some("missing")),
            Err(TransferError::Unavailable)
        ));
    }
}

#[test]
fn availability_never_discovers_external_or_unrelated_credentials() {
    let local = tempdir();
    for (directory, filename) in [
        (".codex", "auth.json"),
        (".claude", ".credentials.json"),
        (".local/share/opencode", "auth.json"),
        (".aws", "credentials"),
    ] {
        let directory = local.path().join(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(filename), b"external sentinel").unwrap();
    }
    let home = local.path().join("jcode");
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        assert_eq!(available_at(&home, provider), Ok(false));
        assert!(!home.exists());
    }
    fs::create_dir(&home).unwrap();
    source(&home, TransferProvider::OpenAi);
    assert_eq!(available_at(&home, TransferProvider::OpenAi), Ok(true));
    assert_eq!(available_at(&home, TransferProvider::Claude), Ok(false));
    let path = home.join("openai-auth.json");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("\"first\"", "\"second\"")).unwrap();
    assert_eq!(
        available_at(&home, TransferProvider::OpenAi),
        Err(TransferError::InvalidStore)
    );
    for (directory, filename) in [
        (".codex", "auth.json"),
        (".claude", ".credentials.json"),
        (".local/share/opencode", "auth.json"),
        (".aws", "credentials"),
    ] {
        assert!(
            fs::read(local.path().join(directory).join(filename)).unwrap() == b"external sentinel"
        );
    }
}

#[test]
fn supported_provider_set_and_expiry_rules_are_explicit() {
    assert_eq!("openai".parse(), Ok(TransferProvider::OpenAi));
    assert_eq!("claude".parse(), Ok(TransferProvider::Claude));
    for unsupported in ["aws", "anthropic", "codex", "auto", "OPENAI", ""] {
        assert_eq!(
            unsupported.parse::<TransferProvider>(),
            Err(TransferError::UnsupportedProvider)
        );
    }
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        let remote = tempdir();
        let mut payload: Value = serde_json::from_slice(&fixture(provider, "synthetic")).unwrap();
        let expiry = match provider {
            TransferProvider::OpenAi => "expires_at",
            TransferProvider::Claude => "expires",
        };
        for expired in [0, -1, 1] {
            payload["credential"][expiry] = json!(expired);
            assert_eq!(
                import_at(
                    remote.path(),
                    provider,
                    &serde_json::to_vec(&payload).unwrap()
                ),
                Err(TransferError::Expired)
            );
        }
        payload["credential"]
            .as_object_mut()
            .unwrap()
            .remove(expiry);
        let result = import_at(
            remote.path(),
            provider,
            &serde_json::to_vec(&payload).unwrap(),
        );
        if provider == TransferProvider::OpenAi {
            assert_eq!(result, Ok(()));
        } else {
            assert_eq!(result, Err(TransferError::InvalidPayload));
        }
    }
}

#[test]
fn openai_jwt_expiry_fallback_is_checked_and_persisted_without_source_mutation() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

    let jwt = |seconds: i64| {
        let claims = serde_json::to_vec(&json!({"exp": seconds})).unwrap();
        format!("synthetic.{}.unsigned", URL_SAFE_NO_PAD.encode(claims))
    };
    let provider = TransferProvider::OpenAi;
    for (token, explicit, expected) in [
        (jwt(1), None, Some(1_000)),
        (jwt(FUTURE / 1_000), None, Some(FUTURE)),
        (jwt(1), Some(FUTURE), Some(FUTURE)),
        ("synthetic-opaque-token".to_string(), None, None),
    ] {
        let local = tempdir();
        let remote = tempdir();
        let source = serde_json::to_vec(&json!({
            "openai_accounts": [{
                "label": "active", "access_token": token,
                "refresh_token": "synthetic-refresh", "expires_at": explicit
            }], "active_openai_account": "active"
        }))
        .unwrap();
        let path = local.path().join("openai-auth.json");
        fs::write(&path, &source).unwrap();
        let incoming = serde_json::to_vec(&json!({
            "version": 1, "provider": "openai", "credential": {
                "access_token": token, "refresh_token": "synthetic-refresh",
                "expires_at": explicit
            }
        }))
        .unwrap();
        if expected == Some(1_000) {
            assert!(matches!(
                export_at(local.path(), provider),
                Err(TransferError::Expired)
            ));
            assert_eq!(
                import_at(remote.path(), provider, &incoming),
                Err(TransferError::Expired)
            );
            assert_eq!(fs::read_dir(remote.path()).unwrap().count(), 0);
        } else {
            let exported = export_at(local.path(), provider).unwrap();
            let value: Value = serde_json::from_slice(exported.as_bytes()).unwrap();
            assert_eq!(value["credential"]["expires_at"].as_i64(), expected);
            // Exercise incoming envelopes without the export-side normalization.
            import_at(remote.path(), provider, &incoming).unwrap();
            let installed: Value =
                serde_json::from_slice(&fs::read(remote.path().join("openai-auth.json")).unwrap())
                    .unwrap();
            assert_eq!(
                installed["openai_accounts"][0]["expires_at"].as_i64(),
                expected
            );
            let reexported = export_at(remote.path(), provider).unwrap();
            assert!(exported.as_bytes() == reexported.as_bytes());
        }
        assert!(fs::read(path).unwrap() == source);
    }
}

#[test]
fn legacy_claude_export_does_not_migrate_the_source() {
    let local = tempdir();
    let bytes = serde_json::to_vec(&json!({"anthropic":{"access":"legacy-access","refresh":"legacy-refresh","expires":FUTURE}})).unwrap();
    fs::write(local.path().join("auth.json"), &bytes).unwrap();
    let payload = export_at(local.path(), TransferProvider::Claude).unwrap();
    assert!(
        std::str::from_utf8(payload.as_bytes())
            .unwrap()
            .contains("legacy-access")
    );
    assert!(fs::read(local.path().join("auth.json")).unwrap() == bytes);
}

#[test]
fn every_existing_destination_is_refused_without_reading_or_modifying_it() {
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        for existing in [
            b"".as_slice(),
            b"{",
            b"{}",
            b"{\"other_provider\":{\"access\":\"untouched\"}}",
            b"{\"OPENAI_API_KEY\":\"untouched\"}",
        ] {
            let remote = tempdir();
            let path = remote.path().join(provider.store_name());
            fs::write(&path, existing).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let before = fs::metadata(&path).unwrap();
            assert_eq!(
                import_at(remote.path(), provider, &fixture(provider, "new")),
                Err(TransferError::ExistingStore)
            );
            assert!(fs::read(&path).unwrap() == existing);
            assert_eq!(before.mode(), fs::metadata(&path).unwrap().mode());
            assert_eq!(fs::read_dir(remote.path()).unwrap().count(), 1);
        }
    }
}

#[test]
fn payload_validation_precedes_all_filesystem_writes_and_errors_are_static() {
    let remote = tempdir();
    let home = remote.path().join("not-created");
    let provider = TransferProvider::OpenAi;
    let valid: Value =
        serde_json::from_slice(&fixture(provider, "synthetic-sensitive-marker")).unwrap();
    let cases = [
        ("version", json!(99), TransferError::UnsupportedVersion),
        ("provider", json!("claude"), TransferError::ProviderMismatch),
        ("provider", json!("aws"), TransferError::InvalidPayload),
        (
            "unexpected",
            json!("synthetic-sensitive-marker"),
            TransferError::InvalidPayload,
        ),
        (
            "credential",
            json!({"access_token":"synthetic-sensitive-marker","refresh_token":""}),
            TransferError::InvalidPayload,
        ),
        (
            "credential",
            json!({"access_token":"synthetic-sensitive-marker","refresh_token":"r","expires_at":1}),
            TransferError::Expired,
        ),
        (
            "credential",
            json!({"access_token":"synthetic-sensitive-marker","refresh_token":"r","api_key":"forbidden"}),
            TransferError::InvalidPayload,
        ),
        (
            "credential",
            json!({"access_token":"synthetic-sensitive-marker","refresh_token":"r","expires_at":"not-an-integer"}),
            TransferError::InvalidPayload,
        ),
    ];
    for (key, value, expected) in cases {
        let mut malformed = valid.clone();
        malformed[key] = value;
        let error =
            import_at(&home, provider, &serde_json::to_vec(&malformed).unwrap()).unwrap_err();
        assert_eq!(error, expected);
        assert!(!format!("{error:?}: {error}").contains("synthetic-sensitive-marker"));
        assert!(!home.exists());
    }
    for bytes in [b"{synthetic-sensitive-marker".as_slice(), b"null", b"[]", b"{\"version\":1,\"version\":1,\"provider\":\"openai\",\"credential\":{}}", b"{\"version\":1,\"provider\":\"openai\",\"credential\":{\"access_token\":\"a\",\"access_token\":\"b\",\"refresh_token\":\"r\"}}"] {
        assert_eq!(import_at(&home, provider, bytes), Err(TransferError::InvalidPayload));
        assert!(!home.exists());
    }
    assert_eq!(
        import_at(&home, provider, &vec![b' '; MAX_TRANSFER_BYTES + 1]),
        Err(TransferError::TooLarge)
    );
    assert!(!home.exists());
}

#[test]
fn source_bounds_malformed_and_expired_stores_fail_closed() {
    let local = tempdir();
    for provider in [TransferProvider::OpenAi, TransferProvider::Claude] {
        assert!(matches!(
            export_at(local.path(), provider),
            Err(TransferError::Unavailable)
        ));
        let path = local.path().join(provider.store_name());
        for bytes in [
            b"null".as_slice(),
            b"[{}]",
            b"{invalid",
            b"{\"openai_accounts\":false,\"anthropic_accounts\":false}",
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(matches!(
                export_at(local.path(), provider),
                Err(TransferError::InvalidStore)
            ));
            assert!(fs::read(&path).unwrap() == bytes);
        }
        fs::write(&path, vec![b' '; MAX_STORE_BYTES + 1]).unwrap();
        assert!(matches!(
            export_at(local.path(), provider),
            Err(TransferError::TooLarge)
        ));
        let original = source(local.path(), provider);
        let text = String::from_utf8(original)
            .unwrap()
            .replace(&FUTURE.to_string(), "1");
        fs::write(&path, text).unwrap();
        assert!(matches!(
            export_at(local.path(), provider),
            Err(TransferError::Expired)
        ));
        let original = source(local.path(), provider);
        let text = String::from_utf8(original)
            .unwrap()
            .replace("selected-refresh", &"x".repeat(MAX_TRANSFER_BYTES));
        fs::write(&path, text).unwrap();
        assert!(matches!(
            export_at(local.path(), provider),
            Err(TransferError::TooLarge)
        ));
    }
}

#[test]
fn symlink_and_nonregular_destinations_cannot_be_followed() {
    let root = tempdir();
    let remote = root.path().join("remote");
    fs::create_dir(&remote).unwrap();
    let target = root.path().join("unrelated");
    fs::write(&target, b"unchanged").unwrap();
    let destination = remote.join("auth.json");
    symlink(&target, &destination).unwrap();
    let payload = fixture(TransferProvider::Claude, "new");
    assert_eq!(
        import_at(&remote, TransferProvider::Claude, &payload),
        Err(TransferError::ExistingStore)
    );
    assert!(fs::read(&target).unwrap() == b"unchanged");
    assert!(export_at(&remote, TransferProvider::Claude).is_err());
    fs::remove_file(&destination).unwrap();
    symlink(root.path().join("missing"), &destination).unwrap();
    assert_eq!(
        import_at(&remote, TransferProvider::Claude, &payload),
        Err(TransferError::ExistingStore)
    );
    assert!(!root.path().join("missing").exists());
    fs::remove_file(&destination).unwrap();
    fs::create_dir(&destination).unwrap();
    assert_eq!(
        import_at(&remote, TransferProvider::Claude, &payload),
        Err(TransferError::ExistingStore)
    );
    let alias = root.path().join("alias");
    symlink(&remote, &alias).unwrap();
    assert_eq!(
        import_at(&alias.join("new"), TransferProvider::Claude, &payload),
        Err(TransferError::UnsafePath)
    );
    assert!(!remote.join("new").exists());
}

#[test]
fn racing_imports_have_exactly_one_winner_and_no_partial_or_leftover_files() {
    let remote = tempdir();
    let home = Arc::new(remote.path().join("jcode"));
    let barrier = Arc::new(Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|index| {
            let home = home.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let payload = fixture(
                    TransferProvider::OpenAi,
                    &format!("synthetic-winner-{index}"),
                );
                barrier.wait();
                import_at(&home, TransferProvider::OpenAi, &payload)
            })
        })
        .collect();
    let results: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(TransferError::ExistingStore))
            .count(),
        7
    );
    let installed = export_at(&home, TransferProvider::OpenAi).unwrap();
    assert!(
        std::str::from_utf8(installed.as_bytes())
            .unwrap()
            .contains("synthetic-winner-")
    );
    assert_eq!(fs::read_dir(home.as_path()).unwrap().count(), 1);
}
