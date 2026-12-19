// Purpose: Replay a synthetic native snapshot after rotation, removal and explicit reset.
// Invariants: Follow verified rotations only and avoid reading the system Keychain.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pins_fixture_tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// └── external: std [test]
//! Purpose: Regress Keychain snapshot continuity without accessing the system Keychain.
use super::*;

fn credentials() -> ClaudeCredentials {
    ClaudeCredentials {
        access_token: "native-snapshot-access".into(),
        refresh_token: "native-snapshot-refresh".into(),
        expires_at: i64::MAX,
        scopes: vec![],
        subscription_type: None,
    }
}
#[test]
fn native_snapshot_joins_verified_rotation_but_not_removed_or_explicitly_reset_grants() {
    for change in [
        "none",
        "remove",
        "equal-upsert",
        "same-pair-setter",
        "unverified-return",
    ] {
        let _home = crate::auth::account_pins::tests::TestHome::new();
        super::super::trust_native_source().unwrap();
        let original = credentials();
        let label =
            super::super::import_native_credentials_into_account_from(original.clone()).unwrap();
        let captured = crate::auth::account_pins::claude_pin(&label).unwrap();
        let (_, expected) =
            super::super::capture_refresh_pin(&captured, &original.refresh_token).unwrap();
        let tokens = crate::auth::oauth::OAuthTokens {
            access_token: "native-successor-access".into(),
            refresh_token: "native-successor-refresh".into(),
            expires_at: i64::MAX,
            id_token: None,
            scopes: vec![],
        };
        super::super::commit_captured_refresh(
            &label,
            Some(&expected),
            &original.refresh_token,
            &tokens,
        )
        .unwrap();
        match change {
            "remove" => super::super::remove_account(&label).unwrap(),
            "equal-upsert" => {
                let row = super::super::list_accounts().unwrap().remove(0);
                super::super::upsert_account(row).unwrap();
            }
            "same-pair-setter" => super::super::update_account_tokens(
                &label,
                &tokens.access_token,
                &tokens.refresh_token,
                tokens.expires_at,
            )
            .unwrap(),
            "unverified-return" => {
                let mut store: serde_json::Value =
                    crate::storage::read_json(&jcode_path().unwrap()).unwrap();
                let previous = store["anthropic_accounts"][0].clone();
                store["anthropic_accounts"][0]["access"] = "unverified-access".into();
                store["anthropic_accounts"][0]["refresh"] = "unverified-refresh".into();
                transfer_lineage(
                    &crate::storage::jcode_dir().unwrap(),
                    &mut store,
                    &previous,
                    "unverified-refresh",
                    false,
                )
                .unwrap();
                std::fs::write(jcode_path().unwrap(), serde_json::to_vec(&store).unwrap()).unwrap();
            }
            _ => {}
        }
        let before = std::fs::read(jcode_path().unwrap()).unwrap();
        let result = super::super::import_native_credentials_into_account_from(original);
        if change == "none" {
            assert_eq!(result.unwrap(), label);
            assert_eq!(
                crate::auth::account_pins::claude_pin(&label)
                    .unwrap()
                    .record_id,
                captured.record_id
            );
            assert_eq!(super::super::resolve_pin(&captured), Some(label.clone()));
            assert_eq!(super::super::list_accounts().unwrap().len(), 1);
        } else {
            assert!(result.is_err(), "{change}");
        }
        assert_eq!(
            std::fs::read(jcode_path().unwrap()).unwrap(),
            before,
            "{change}"
        );
    }
}
