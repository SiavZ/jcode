// Purpose: Exercise generic external approval changes, renamed records and quota retention after refresh.
// Invariants: Do not overwrite newer usage or shorten a polling deadline when a verified grant rotates.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_usage_rotation_tests.rs
// ├── crates/jcode-base/src/auth/claude_validation_refresh_tests.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Regress saved Claude source authority and refresh continuity.
use super::*;

#[tokio::test]
async fn claude_refresh_cas_all_generic_external_sources_observe_approval_and_token_changes() {
    use crate::auth::external::ExternalAuthSource;
    use crate::config::Config;
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _trust = EnvGuard::set("JCODE_TRUSTED_EXTERNAL_AUTH_SOURCES", None);
    let _native = EnvGuard::set("CLAUDE_CODE_OAUTH_TOKEN", None);
    let config_dir = sandbox.root().join("unused-native-config");
    let _config = EnvGuard::set("CLAUDE_CONFIG_DIR", Some(config_dir.as_os_str()));
    let competing_path = ExternalAuthSource::OpenCode.path().unwrap();
    let add_competing_source = || {
        std::fs::create_dir_all(competing_path.parent().unwrap()).unwrap();
        std::fs::write(
            &competing_path,
            serde_json::json!({"anthropic":{"type":"oauth", "access":"competing-access",
                "refresh":"competing-refresh", "expires":i64::MAX}})
            .to_string(),
        )
        .unwrap();
        Config::allow_external_auth_source_for_path(
            ExternalAuthSource::OpenCode.source_id(),
            &competing_path,
        )
        .unwrap();
        assert_eq!(
            crate::auth::external::load_anthropic_oauth_tokens()
                .unwrap()
                .refresh_token,
            "competing-refresh"
        );
    };
    for source in [
        ExternalAuthSource::Pi,
        ExternalAuthSource::OpenClaw,
        ExternalAuthSource::Hermes,
    ] {
        let entry = serde_json::json!({"type":"oauth", "provider":"anthropic",
            "access":"external-access", "refresh":"external-refresh", "expires":1});
        let body = match source {
            ExternalAuthSource::Pi => serde_json::json!({"anthropic":entry}),
            ExternalAuthSource::OpenClaw => serde_json::json!({"version":1,
                "profiles":{"anthropic:default":entry}}),
            ExternalAuthSource::Hermes => serde_json::json!({"version":1,
                "credential_pool":{"anthropic":[{"auth_type":"oauth_external",
                    "access_token":"external-access", "refresh_token":"external-refresh",
                    "expires_at_ms":1}]}}),
            _ => unreachable!(),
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
            "revoke",
            "source-replaced",
            "label-claimed",
            "success",
            "shadowed-before",
            "shadowed-during",
            "shadowed-revoke",
            "shadowed-replace",
        ] {
            if competing_path.exists() {
                Config::revoke_external_auth_source_for_path(
                    ExternalAuthSource::OpenCode.source_id(),
                    &competing_path,
                )
                .unwrap();
                std::fs::remove_file(&competing_path).unwrap();
            }
            claude::save_auth_file(&JcodeAuthFile::default()).unwrap();
            std::fs::write(&path, body.to_string()).unwrap();
            Config::allow_external_auth_source_for_path(source.source_id(), &path).unwrap();
            assert_eq!(
                claude::load_credentials().unwrap().refresh_token,
                "external-refresh"
            );
            if matches!(
                change,
                "shadowed-before" | "shadowed-revoke" | "shadowed-replace"
            ) {
                add_competing_source();
            }
            let mut before = Vec::new();
            let mut polled = false;
            let result = refresh_claude_tokens_with("external-refresh", "work", async {
                polled = true;
                if change == "shadowed-during" {
                    add_competing_source();
                }
                match change {
                    "revoke" | "shadowed-revoke" => {
                        Config::revoke_external_auth_source_for_path(source.source_id(), &path)
                            .unwrap()
                    }
                    "source-replaced" | "shadowed-replace" => std::fs::write(
                        &path,
                        body.to_string()
                            .replace("external-refresh", "replacement-refresh"),
                    )
                    .unwrap(),
                    "label-claimed" => seed(),
                    "success" | "shadowed-before" | "shadowed-during" => (),
                    _ => unreachable!(),
                }
                before = auth_bytes();
                Ok(rotated())
            })
            .await;
            assert!(
                polled,
                "{source:?} {change}: refresh was rejected before the request"
            );
            if matches!(change, "success" | "shadowed-before" | "shadowed-during") {
                result.unwrap();
                assert_eq!(
                    claude::load_auth_file().unwrap().anthropic_accounts[0].refresh,
                    "rotated-refresh"
                );
            } else {
                let error = result.unwrap_err().to_string();
                assert!(!error.contains("external-refresh"));
                assert_eq!(auth_bytes(), before, "{source:?} {change}");
            }
        }
        Config::revoke_external_auth_source_for_path(source.source_id(), &path).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn verified_refresh_retains_quota_and_longest_polling_deadline_without_overwriting_newer_data() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _global = EnvGuard::set(
        "JCODE_GLOBAL_HOME",
        Some(sandbox.root().join("global").as_os_str()),
    );
    let mut original = login("claude-otter", "quota-cas-original-refresh");
    original.access = "quota-cas-original-access".into();
    original.expires = i64::MAX;
    let label = claude::upsert_account(original.clone()).unwrap();
    let mut tokens = rotated();
    tokens.access_token = "quota-cas-rotated-access".into();
    tokens.refresh_token = "quota-cas-rotated-refresh".into();
    tokens.expires_at = i64::MAX;
    let headers = |ratio: &str| {
        let reset = (chrono::Utc::now() + chrono::Duration::days(1))
            .timestamp()
            .to_string();
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in [
            ("anthropic-ratelimit-unified-5h-utilization", ratio),
            ("anthropic-ratelimit-unified-7d-utilization", ratio),
            ("anthropic-ratelimit-unified-5h-reset", reset.as_str()),
            ("anthropic-ratelimit-unified-7d-reset", reset.as_str()),
        ] {
            headers.insert(name, value.parse().unwrap());
        }
        headers
    };
    crate::usage::record_anthropic_response_limits(&original.access, Some(&label), &headers("0.8"));
    let path = sandbox.root().join("anthropic_usage_cache.json");
    let mut stored: serde_json::Value = crate::storage::read_json(&path).unwrap();
    let old_key = stored.as_object().unwrap().keys().next().unwrap().clone();
    let deadline = chrono::Utc::now().timestamp_millis() + 3_600_000;
    stored[&old_key]["retry_not_before_ms"] = serde_json::json!(deadline);
    crate::storage::write_json_secret(&path, &stored).unwrap();
    crate::usage::record_anthropic_response_limits(&original.access, Some(&label), &headers("0.8"));
    // Another process already observed newer quota with the rotated credential.
    crate::usage::record_anthropic_response_limits(
        &tokens.access_token,
        Some(&label),
        &headers("0.2"),
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(refresh_claude_tokens_with(
            &original.refresh,
            &label,
            async { Ok(tokens.clone()) },
        ))
        .unwrap();
    let snapshot = crate::usage::cached_account_usage_snapshot(
        crate::usage::MultiAccountProviderKind::Anthropic,
        &label,
    )
    .unwrap();
    assert_eq!(snapshot.five_hour_ratio, Some(0.2));
    let data = runtime
        .block_on(crate::usage::fetch_usage_for_access_token(
            &tokens.access_token,
        ))
        .unwrap();
    assert!(
        data.refresh_after.unwrap()
            > std::time::Instant::now() + std::time::Duration::from_secs(3500)
    );
    let stored: serde_json::Value = crate::storage::read_json(&path).unwrap();
    assert!(!stored.as_object().unwrap().contains_key(&old_key));
    let entry = stored.as_object().unwrap().values().next().unwrap();
    assert_eq!(entry["retry_not_before_ms"].as_i64(), Some(deadline));
    assert!((entry["last_good"]["five_hour"].as_f64().unwrap() - 0.2).abs() < 0.000001);
}

#[tokio::test]
async fn claude_refresh_cas_follows_the_transactional_account_rename_api() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    seed();
    let original = crate::auth::account_pins::claude_pin("work").unwrap();
    refresh_claude_tokens_with("original-refresh", "work", async {
        crate::auth::claude::rename_account("work", "Renamed Work").unwrap();
        let renamed = crate::auth::claude::pin_for_label("Renamed Work").unwrap();
        assert_eq!(renamed.record_id, original.record_id);
        Ok(rotated())
    })
    .await
    .unwrap();
    let (credentials, label) = crate::auth::account_pins::load_claude(&original).unwrap();
    assert_eq!(label, "Renamed Work");
    assert_eq!(credentials.access_token, "rotated-access");
    assert_eq!(credentials.refresh_token, "rotated-refresh");
}
#[path = "claude_usage_rotation_tests.rs"]
mod usage_rotation;

#[path = "claude_external_refresh_tests.rs"]
mod external_source;

#[path = "claude_validation_refresh_tests.rs"]
mod validation_refresh;
