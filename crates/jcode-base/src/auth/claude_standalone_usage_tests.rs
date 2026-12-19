// Purpose: Check quota carryover after a standalone external Claude grant rotates.
// Invariants: A failed or unverified publication cannot transfer cached usage to the successor.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_standalone_usage_tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── external: chrono [test]
// ├── external: hex [test]
// ├── external: serde_json [test]
// ├── external: sha2 [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
//! Purpose: Carry cached standalone external-Claude usage only after verified refresh publication.
use super::*;
use crate::auth::external::ExternalAuthSource;
fn usage_key(token: &str) -> String {
    use sha2::Digest;
    format!(
        "token:sha256:{}",
        hex::encode(sha2::Sha256::digest(token.as_bytes()))
    )
}
#[tokio::test]
async fn standalone_refresh_carries_usage_only_after_verified_publication() {
    for outcome in ["failed-store", "empty-grant", "success", "superseded"] {
        let (fixture, path, mut members) = standalone_fixture();
        let id = uuid::Uuid::new_v4();
        let access = format!("standalone-quota-{id}");
        let refresh = format!("standalone-refresh-{id}");
        members["profiles"]["anthropic:a"]["access"] = serde_json::json!(access);
        members["profiles"]["anthropic:a"]["refresh"] = serde_json::json!(refresh);
        std::fs::write(&path, members.to_string()).unwrap();
        let foreign = std::fs::read(&path).unwrap();
        let (selected, source) = fixture.source();
        assert_eq!(selected.access_token, access);
        // A missing cache must fail locally before any provider HTTP request.
        std::fs::write(
            fixture.sandbox.root().join("anthropic_usage_locks"),
            b"no probes",
        )
        .unwrap();
        let usage_path = fixture.sandbox.root().join("anthropic_usage_cache.json");
        let old_key = usage_key(&access);
        let now = chrono::Utc::now();
        let deadline = now.timestamp_millis() + 3_600_000;
        let reset = (now + chrono::Duration::hours(2)).to_rfc3339();
        let stored = serde_json::json!({old_key.clone(): {
            "last_good": {"fetched_unix_ms": now.timestamp_millis(),
                "five_hour": 0.8, "seven_day": 0.6,
                "five_hour_resets_at": reset, "seven_day_resets_at": reset,
                "seven_day_opus": null, "model_scoped": [], "extra_usage_enabled": false},
            "error": "Usage API error (429)", "error_unix_ms": now.timestamp_millis(),
            "retry_not_before_ms": deadline
        }});
        crate::storage::write_json_secret(&usage_path, &stored).unwrap();
        let before = stored.clone();
        // The house synchronous accessor reads fresh shared backoff before the
        // coordination lock; this also primes the token cache without HTTP.
        let previous =
            crate::usage::fetch_usage_for_account_sync(&access, &refresh, i64::MAX).unwrap();
        assert_eq!((previous.five_hour, previous.seven_day), (0.8, 0.6));
        assert!(previous.last_error.as_deref().unwrap().contains("429"));
        let mut candidate = fresh_rotation();
        candidate.access_token = format!("standalone-successor-{id}");
        candidate.refresh_token = format!("standalone-successor-refresh-{id}");
        let mut winner = candidate.clone();
        winner.access_token = format!("standalone-winner-{id}");
        winner.refresh_token = format!("standalone-winner-refresh-{id}");
        let result = refresh_external_with(&refresh, &source, |_| async {
            match outcome {
                "failed-store" => {
                    std::fs::create_dir(fixture.cache()).unwrap();
                    assert!(crate::storage::write_json_secret(&fixture.cache(), &stored).is_err());
                }
                "empty-grant" => candidate.refresh_token.clear(),
                "superseded" => source.commit(&selected, &winner).unwrap(),
                "success" => (),
                _ => unreachable!(),
            }
            Ok(candidate.clone())
        })
        .await;
        let carried_access = match outcome {
            "success" => {
                assert_eq!(result.unwrap().access_token, candidate.access_token);
                &candidate.access_token
            }
            "superseded" => {
                assert!(result.is_err());
                assert_eq!(source.reload().unwrap().access_token, winner.access_token);
                &winner.access_token
            }
            _ => {
                assert!(result.is_err());
                let after: serde_json::Value = crate::storage::read_json(&usage_path).unwrap();
                assert_eq!(after, before, "{outcome}");
                assert_eq!(std::fs::read(&path).unwrap(), foreign);
                continue;
            }
        };
        let after: serde_json::Value = crate::storage::read_json(&usage_path).unwrap();
        let new_key = usage_key(carried_access);
        assert_eq!(
            after[&new_key]["last_good"], before[&old_key]["last_good"],
            "{outcome}"
        );
        assert_eq!(after[&new_key]["retry_not_before_ms"], deadline);
        assert_eq!(after[&new_key]["error"], before[&old_key]["error"]);
        assert!(after.get(&old_key).is_none());
        if outcome == "superseded" {
            assert!(after.get(usage_key(&candidate.access_token)).is_none());
        }
        let data = crate::usage::fetch_usage_for_access_token(carried_access)
            .await
            .unwrap();
        assert_eq!((data.five_hour, data.seven_day), (0.8, 0.6));
        assert!(data.last_error.as_deref().unwrap().contains("429"));
        assert!(
            data.refresh_after.unwrap()
                > std::time::Instant::now() + std::time::Duration::from_secs(3500)
        );
        assert_eq!(std::fs::read(&path).unwrap(), foreign);
        assert!(claude::list_accounts().unwrap().is_empty());
    }
}

fn standalone_fixture() -> (ExternalFixture, std::path::PathBuf, serde_json::Value) {
    let fixture = ExternalFixture::new();
    claude::remove_account("work").unwrap();
    assert!(claude::list_accounts().unwrap().is_empty());
    crate::config::Config::revoke_external_auth_source_for_path(
        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &fixture.external,
    )
    .unwrap();
    let kind = ExternalAuthSource::OpenClaw;
    let path = kind.path().unwrap();
    assert!(path.starts_with(fixture.sandbox.root()));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let members = serde_json::json!({"profiles": {
        "anthropic:a": {"type":"oauth", "access":"copy-a-access", "refresh":"copy-refresh", "expires":i64::MAX},
        "anthropic:b": {"type":"oauth", "access":"copy-b-access", "refresh":"copy-refresh", "expires":i64::MAX}
    }});
    std::fs::write(&path, members.to_string()).unwrap();
    crate::config::Config::allow_external_auth_source_for_path(kind.source_id(), &path).unwrap();
    (fixture, path, members)
}
