// Purpose: Exercise native environment import, legacy recovery, source reordering and grants sharing access tokens.
// Invariants: A label or shared access token alone cannot authorize a different refresh grant.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[tokio::test]
async fn shared_grant_native_environment_keeps_saved_and_source_on_one_rotation() {
    let (fixture, pin, default) = shared_fixture();
    crate::config::Config::revoke_external_auth_source_for_path(
        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &fixture.external,
    )
    .unwrap();
    let original = std::fs::read_to_string(&fixture.external).unwrap();
    let _native = EnvGuard::set(
        "CLAUDE_CODE_OAUTH_TOKEN",
        Some(std::ffi::OsStr::new(&original)),
    );
    claude::trust_native_source().unwrap();
    let (_, source) = fixture.source();
    refresh_external_with("external-source-refresh", &source, |_| async {
        Ok(fresh_rotation())
    })
    .await
    .unwrap();
    assert_eq!(
        crate::auth::account_pins::load_claude(&pin)
            .unwrap()
            .0
            .refresh_token,
        "rotated-refresh"
    );
    assert_eq!(fixture.source().0.refresh_token, "rotated-refresh");
    assert_eq!(jcode_env::var("CLAUDE_CODE_OAUTH_TOKEN").unwrap(), original);
    assert_eq!(
        claude::load_auth_file().unwrap().active_anthropic_account,
        Some(default)
    );
}

#[tokio::test]
async fn shared_grant_legacy_private_successor_is_recovered_without_redeeming_old_grant() {
    let fixture = ExternalFixture::new();
    let (_, source) = fixture.source();
    refresh_external_with("external-source-refresh", &source, |_| async {
        Ok(fresh_rotation())
    })
    .await
    .unwrap();
    claude::update_account_tokens(
        "work",
        "external-source-access",
        "external-source-refresh",
        1,
    )
    .unwrap();
    let (_, joined) = fixture.source();
    let tokens = refresh_external_with("external-source-refresh", &joined, |_| async {
        panic!("a verified private successor must be recovered before exchange")
    })
    .await
    .unwrap();
    assert_eq!(tokens.refresh_token, "rotated-refresh");
    assert_eq!(
        claude::load_credentials_for_account("work")
            .unwrap()
            .refresh_token,
        "rotated-refresh"
    );
}

#[tokio::test]
async fn shared_grant_persisted_binding_cannot_fall_back_to_a_label_pin() {
    let (fixture, pin, _) = shared_fixture();
    let (_, source) = fixture.source();
    source.bind_saved(&pin).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&auth_bytes()).unwrap();
    for record in [
        serde_json::Value::Null,
        serde_json::json!(uuid::Uuid::new_v4().to_string()),
    ] {
        let mut stored = original.clone();
        for entry in stored["_claude_source_bindings"]
            .as_object_mut()
            .unwrap()
            .values_mut()
        {
            entry["record_id"] = record.clone();
        }
        crate::storage::write_json_secret(&claude::jcode_path().unwrap(), &stored).unwrap();
        assert!(claude::load_credentials_with_source().is_err());
    }
}

#[tokio::test]
async fn shared_grant_all_approved_members_keep_the_saved_successor_after_reordering() {
    use crate::auth::external::ExternalAuthSource;
    let (fixture, _, _) = shared_fixture();
    crate::config::Config::revoke_external_auth_source_for_path(
        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &fixture.external,
    )
    .unwrap();
    let source = ExternalAuthSource::OpenClaw;
    let path = source.path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let member = serde_json::json!({"type":"oauth", "access":"member-first-access",
        "refresh":"external-source-refresh", "expires":i64::MAX});
    let mut second = member.clone();
    second["access"] = serde_json::json!("member-second-access");
    let mut original =
        serde_json::json!({"profiles": {"anthropic:first":member, "anthropic:second":second}});
    std::fs::write(&path, original.to_string()).unwrap();
    crate::config::Config::allow_external_auth_source_for_path(source.source_id(), &path).unwrap();
    refresh_claude_tokens_for_account_with("external-source-refresh", "work", |_| async {
        Ok(fresh_rotation())
    })
    .await
    .unwrap();
    // The second member shared the grant, but not the first member's bearer.
    original["profiles"]
        .as_object_mut()
        .unwrap()
        .remove("anthropic:first");
    std::fs::write(&path, original.to_string()).unwrap();
    let (selected, proof) = fixture.source();
    assert_eq!(selected.refresh_token, "rotated-refresh");
    let joined = refresh_external_with("external-source-refresh", &proof, |_| async {
        panic!("a reordered alias must not redeem the spent grant")
    })
    .await
    .unwrap();
    assert_eq!(joined.refresh_token, "rotated-refresh");
}

#[tokio::test]
async fn shared_access_with_distinct_grants_keeps_import_and_refresh_authority_separate() {
    use crate::auth::external::ExternalAuthSource;
    for prepare_saved in [false, true] {
        let fixture = ExternalFixture::new();
        let mut original = claude::load_claude_code_credentials().unwrap();
        original.expires_at = 0;
        let external = ExternalAuthSource::OpenClaw;
        let path = external.path().unwrap();
        assert!(path.starts_with(fixture.sandbox.root()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&serde_json::json!({"profiles": {
            "anthropic:b": {"type":"oauth", "access":original.access_token,
                "refresh":"independent-b-refresh", "expires":0}
        }}))
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();
        crate::config::Config::allow_external_auth_source_for_path(external.source_id(), &path)
            .unwrap();
        let foreign = std::fs::read(&fixture.external).unwrap();
        let a = claude::import_native_credentials_into_account_from(original.clone()).unwrap();
        let pin_a = crate::auth::account_pins::claude_pin(&a).unwrap();
        let a_grant = if prepare_saved {
            refresh_claude_tokens_for_account_with(&original.refresh_token, &a, |grant| {
                assert_eq!(grant, original.refresh_token);
                async {
                    let mut tokens = fresh_rotation();
                    tokens.refresh_token = "independent-a-initial".into();
                    Ok(tokens)
                }
            })
            .await
            .unwrap();
            "independent-a-initial"
        } else {
            original.refresh_token.as_str()
        };
        let b = claude::ExternalClaudeRefreshSource::capture_tokens(
            &original.access_token,
            "independent-b-refresh",
        )
        .unwrap();
        let seen = std::cell::RefCell::new(None);
        let refreshed = refresh_external_with("independent-b-refresh", &b, |grant| {
            *seen.borrow_mut() = Some(grant);
            async { Ok(fresh_rotation()) }
        })
        .await
        .unwrap();
        assert_eq!(seen.borrow().as_deref(), Some("independent-b-refresh"));
        assert_eq!(refreshed.refresh_token, "rotated-refresh");
        assert!(b.saved_pin().is_none());
        assert_eq!(b.reload().unwrap().refresh_token, "rotated-refresh");
        assert_eq!(
            crate::auth::account_pins::load_claude(&pin_a)
                .unwrap()
                .0
                .refresh_token,
            a_grant
        );
        let b = claude::import_native_credentials_into_account_from(claude::ClaudeCredentials {
            access_token: original.access_token.clone(),
            refresh_token: "independent-b-refresh".into(),
            ..original.clone()
        })
        .unwrap();
        let pin_b = crate::auth::account_pins::claude_pin(&b).unwrap();
        assert_ne!(pin_a.record_id, pin_b.record_id);
        refresh_claude_tokens_for_account_with(a_grant, &a, |grant| {
            assert_eq!(grant, a_grant);
            async {
                let mut tokens = fresh_rotation();
                tokens.refresh_token = "independent-a-successor".into();
                Ok(tokens)
            }
        })
        .await
        .unwrap();
        assert_eq!(
            crate::auth::account_pins::load_claude(&pin_a)
                .unwrap()
                .0
                .refresh_token,
            "independent-a-successor"
        );
        assert_eq!(
            crate::auth::account_pins::load_claude(&pin_b)
                .unwrap()
                .0
                .refresh_token,
            "rotated-refresh"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read(&fixture.external).unwrap(), foreign);
    }
}
