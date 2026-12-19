// Purpose: Change native approval, source priority and member ordering during a Claude refresh.
// Invariants: A retained witness follows only the original approved credentials across source reordering.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Regress saved Claude source authority and refresh continuity.
use super::*;

#[tokio::test]
async fn external_refresh_native_env_and_generic_source_recheck_consent() {
    for native in [true, false] {
        let fixture = ExternalFixture::new();
        crate::config::Config::revoke_external_auth_source_for_path(
            claude::CLAUDE_CODE_AUTH_SOURCE_ID,
            &fixture.external,
        )
        .unwrap();
        let mut saved = claude::load_auth_file().unwrap();
        saved.anthropic_accounts[0].expires = 1;
        claude::save_auth_file(&saved).unwrap();
        let generic = crate::auth::external::ExternalAuthSource::Pi;
        let generic_path = generic.path().unwrap();
        if native {
            crate::env::set_var(
                "CLAUDE_CODE_OAUTH_TOKEN",
                serde_json::json!({"claudeAiOauth": {
                    "accessToken":"native-source-access", "refreshToken":"native-source-refresh",
                    "expiresAt":chrono::Utc::now().timestamp_millis()+120_000
                }})
                .to_string(),
            );
            claude::trust_native_source().unwrap();
        } else {
            assert!(generic_path.starts_with(fixture.sandbox.root()));
            std::fs::create_dir_all(generic_path.parent().unwrap()).unwrap();
            std::fs::write(&generic_path, serde_json::json!({"anthropic": {
                "type":"oauth", "access":"generic-source-access", "refresh":"generic-source-refresh",
                "expires":chrono::Utc::now().timestamp_millis()+120_000
            }}).to_string()).unwrap();
            crate::auth::external::trust_external_auth_source(generic).unwrap();
        }
        let unrelated = crate::auth::external::ExternalAuthSource::OpenCode;
        let unrelated_path = unrelated.path().unwrap();
        if !native {
            assert!(unrelated_path.starts_with(fixture.sandbox.root()));
            std::fs::create_dir_all(unrelated_path.parent().unwrap()).unwrap();
            std::fs::write(&unrelated_path, "{}").unwrap();
            crate::auth::external::trust_external_auth_source(unrelated).unwrap();
        }
        let (selected, source) = fixture.source();
        if !native {
            crate::config::Config::revoke_external_auth_source_for_path(
                unrelated.source_id(),
                &unrelated_path,
            )
            .unwrap();
            std::fs::remove_file(&unrelated_path).unwrap();
        }
        let before = auth_bytes();
        refresh_external_with(&selected.refresh_token, &source, |token| async move {
            assert_eq!(
                token,
                if native {
                    "native-source-refresh"
                } else {
                    "generic-source-refresh"
                }
            );
            Ok(fresh_rotation())
        })
        .await
        .unwrap();
        assert_eq!(
            claude::load_credentials().unwrap().access_token,
            "rotated-access"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(fixture.cache())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        let cache_before = std::fs::read(fixture.cache()).unwrap();
        if native {
            crate::config::Config::revoke_external_auth_source(
                claude::CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID,
            )
            .unwrap();
        } else {
            crate::config::Config::revoke_external_auth_source_for_path(
                generic.source_id(),
                &generic_path,
            )
            .unwrap();
        }
        assert!(
            refresh_external_with(&selected.refresh_token, &source, |_| async {
                panic!("revoked external sources cannot reach the refresh endpoint")
            })
            .await
            .is_err()
        );
        assert_eq!(std::fs::read(fixture.cache()).unwrap(), cache_before);
        assert_eq!(auth_bytes(), before);
    }
}

#[tokio::test]
async fn claude_refresh_cas_external_priority_changes_keep_the_original_login() {
    use crate::auth::external::ExternalAuthSource;
    use crate::config::Config;
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _trust = EnvGuard::set("JCODE_TRUSTED_EXTERNAL_AUTH_SOURCES", None);
    let _native = EnvGuard::set("CLAUDE_CODE_OAUTH_TOKEN", None);
    let config_dir = sandbox.root().join("unused-native-config");
    let _config = EnvGuard::set("CLAUDE_CONFIG_DIR", Some(config_dir.as_os_str()));
    for source in [ExternalAuthSource::OpenClaw, ExternalAuthSource::Hermes] {
        let entry = if source == ExternalAuthSource::OpenClaw {
            serde_json::json!({"type":"oauth", "access":"external-access",
                "refresh":"external-refresh", "expires":1})
        } else {
            serde_json::json!({"auth_type":"oauth_external", "access_token":"external-access",
                "refresh_token":"external-refresh", "expires_at_ms":1})
        };
        let other: serde_json::Value =
            serde_json::from_str(&entry.to_string().replace("external-", "other-")).unwrap();
        let original = if source == ExternalAuthSource::OpenClaw {
            serde_json::json!({"profiles":{"anthropic:default":entry}})
        } else {
            serde_json::json!({"credential_pool":{"anthropic":[entry]}})
        };
        let reordered = if source == ExternalAuthSource::OpenClaw {
            serde_json::json!({"profiles":{"anthropic:default":other,
                "anthropic:secondary":entry}})
        } else {
            serde_json::json!({"credential_pool":{"anthropic":[other,entry]}})
        };
        let path = if source == ExternalAuthSource::OpenClaw {
            sandbox
                .root()
                .join("external/.openclaw/agents/main/agent/auth-profiles.json")
        } else {
            source.path().unwrap()
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for change in [
            "secondary-before",
            "reordered-during",
            "revoked",
            "replaced",
            "other-provider",
            "non-oauth",
        ] {
            claude::save_auth_file(&JcodeAuthFile::default()).unwrap();
            let mut initial = if change == "secondary-before" {
                reordered.clone()
            } else {
                original.clone()
            };
            if change == "other-provider" {
                if source == ExternalAuthSource::OpenClaw {
                    initial["profiles"]["anthropic:default"]["provider"] =
                        serde_json::json!("openai");
                } else {
                    initial["credential_pool"]["openai"] =
                        initial["credential_pool"]["anthropic"].take();
                }
            }
            if change == "non-oauth" {
                if source == ExternalAuthSource::OpenClaw {
                    initial["profiles"]["anthropic:default"]["type"] = serde_json::json!("api_key");
                } else {
                    initial["credential_pool"]["anthropic"][0]["auth_type"] =
                        serde_json::json!("api_key");
                }
            }
            std::fs::write(&path, initial.to_string()).unwrap();
            Config::allow_external_auth_source_for_path(source.source_id(), &path).unwrap();
            let mut polled = false;
            let mut before = auth_bytes();
            let result = refresh_claude_tokens_with("external-refresh", "work", async {
                polled = true;
                let updated = if change == "replaced" {
                    reordered
                        .to_string()
                        .replace("external-refresh", "replacement-refresh")
                } else {
                    reordered.to_string()
                };
                std::fs::write(&path, updated).unwrap();
                if change == "revoked" {
                    Config::revoke_external_auth_source_for_path(source.source_id(), &path)
                        .unwrap();
                }
                before = auth_bytes();
                Ok(rotated())
            })
            .await;
            assert_eq!(
                polled,
                !matches!(change, "other-provider" | "non-oauth"),
                "{source:?} {change}"
            );
            if matches!(change, "secondary-before" | "reordered-during") {
                result.unwrap();
                assert_eq!(
                    claude::load_auth_file().unwrap().anthropic_accounts[0].refresh,
                    "rotated-refresh"
                );
            } else {
                assert!(result.is_err(), "{source:?} {change}");
                assert_eq!(auth_bytes(), before, "{source:?} {change}");
            }
        }
        Config::revoke_external_auth_source_for_path(source.source_id(), &path).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

#[tokio::test]
async fn external_source_witness_survives_member_reordering_without_crossing_credentials() {
    use crate::auth::external::ExternalAuthSource;
    use crate::config::Config;
    for kind in [ExternalAuthSource::OpenClaw, ExternalAuthSource::Hermes] {
        for change in [
            "before",
            "during",
            "access",
            "removed",
            "revoked",
            "successors",
        ] {
            let fixture = ExternalFixture::new();
            Config::revoke_external_auth_source_for_path(
                claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                &fixture.external,
            )
            .unwrap();
            let mut auth = claude::load_auth_file().unwrap();
            auth.anthropic_accounts[0].expires = 1;
            claude::save_auth_file(&auth).unwrap();
            let entry = if kind == ExternalAuthSource::OpenClaw {
                serde_json::json!({"type":"oauth", "access":"member-access",
                    "refresh":"member-refresh", "expires":i64::MAX})
            } else {
                serde_json::json!({"auth_type":"oauth_external", "access_token":"member-access",
                    "refresh_token":"member-refresh", "expires_at_ms":i64::MAX})
            };
            let other: serde_json::Value =
                serde_json::from_str(&entry.to_string().replace("member-", "other-")).unwrap();
            let original = if kind == ExternalAuthSource::OpenClaw {
                serde_json::json!({"profiles":{"anthropic:default":entry}})
            } else {
                serde_json::json!({"credential_pool":{"anthropic":[entry]}})
            };
            let reordered = if kind == ExternalAuthSource::OpenClaw {
                serde_json::json!({"profiles":{"anthropic:default":other,
                    "anthropic:secondary":entry}})
            } else {
                serde_json::json!({"credential_pool":{"anthropic":[other,entry]}})
            };
            let path = if kind == ExternalAuthSource::OpenClaw {
                fixture
                    .sandbox
                    .root()
                    .join("external/.openclaw/agents/main/agent/auth-profiles.json")
            } else {
                kind.path().unwrap()
            };
            assert!(path.starts_with(fixture.sandbox.root()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, original.to_string()).unwrap();
            Config::allow_external_auth_source_for_path(kind.source_id(), &path).unwrap();
            let (selected, source) = fixture.source();
            assert_eq!(selected.refresh_token, "member-refresh");
            if change == "before" {
                std::fs::write(&path, reordered.to_string()).unwrap();
            }
            let before = auth_bytes();
            let mut foreign_after = Vec::new();
            let result = refresh_external_with(&selected.refresh_token, &source, |token| {
                assert_eq!(token, "member-refresh");
                async {
                    let updated = match change {
                        "access" => reordered
                            .to_string()
                            .replace("member-access", "replacement-access"),
                        "removed" => reordered.to_string().replace("member-", "removed-"),
                        _ => reordered.to_string(),
                    };
                    std::fs::write(&path, updated).unwrap();
                    if change == "revoked" {
                        Config::revoke_external_auth_source_for_path(kind.source_id(), &path)
                            .unwrap();
                    }
                    foreign_after = std::fs::read(&path).unwrap();
                    Ok(fresh_rotation())
                }
            })
            .await;
            assert_eq!(auth_bytes(), before, "{kind:?} {change}");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                foreign_after,
                "{kind:?} {change}"
            );
            if matches!(change, "before" | "during" | "successors") {
                assert_eq!(result.unwrap().access_token, "rotated-access");
                assert_eq!(source.reload().unwrap().access_token, "rotated-access");
                // Startup still selects the new preferred member, with its own rotation.
                let (preferred, preferred_source) = fixture.source();
                assert_eq!(preferred.refresh_token, "other-refresh");
                if change == "successors" {
                    let mut successor = fresh_rotation();
                    successor.access_token = "other-successor-access".into();
                    successor.refresh_token = "other-successor-refresh".into();
                    refresh_external_with(
                        &preferred.refresh_token,
                        &preferred_source,
                        |token| async move {
                            assert_eq!(token, "other-refresh");
                            Ok(successor)
                        },
                    )
                    .await
                    .unwrap();
                    assert_eq!(source.reload().unwrap().access_token, "rotated-access");
                    assert_eq!(
                        preferred_source.reload().unwrap().access_token,
                        "other-successor-access"
                    );
                }
            } else {
                assert!(result.is_err(), "{kind:?} {change}");
                assert!(!fixture.cache().exists(), "{kind:?} {change}");
            }
        }
    }
}
