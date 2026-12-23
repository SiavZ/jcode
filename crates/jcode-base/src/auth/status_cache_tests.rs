// Purpose: Check mobile presence against cached authentication state and reject expired full snapshots during fast checks.
// Invariants: Presence must return promptly on contention and must never reuse stale snapshots or snapshots from another home.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_cache_tests.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/mobile_runner_usage.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use crate::auth::test_sandbox;

#[test]
fn mobile_presence_auth_cache_is_read_only_fresh_and_home_scoped() {
    let _sandbox = test_sandbox::AuthTestSandbox::new().unwrap();
    let _project = jcode_env::EnvVarGuard::remove("GOOGLE_CLOUD_PROJECT");
    let usage = || {
        serde_json::to_value(crate::mobile_runner::LiveAccountUsage::from_cached(
            &[],
            &[],
        ))
        .unwrap()
    };
    assert_eq!(usage(), serde_json::json!([]));
    let mut cache = AUTH_STATUS_FAST_CACHE.try_write().unwrap();
    assert!(cache.is_none());
    let auth = AuthStatus {
        openai_has_api_key: true,
        gemini: AuthState::Available,
        gemini_uses_api_key: true,
        ..Default::default()
    };
    *cache = Some((auth, Instant::now(), auth_cache_home_key()));
    assert_eq!(usage(), serde_json::json!([]));
    drop(cache);
    assert_eq!(
        usage(),
        serde_json::json!([{"provider":"openai", "auth_method":"api_key"}])
    );
    let _project = jcode_env::EnvVarGuard::set("GOOGLE_CLOUD_PROJECT", "private-project");
    assert_eq!(
        usage(),
        serde_json::json!([
            {"provider":"openai", "auth_method":"api_key"},
            {"provider":"gemini", "auth_method":"api_key"}
        ])
    );
    {
        let _other = jcode_env::EnvVarGuard::set("JCODE_HOME", "different-home");
        assert_eq!(usage(), serde_json::json!([]));
    }
    AUTH_STATUS_FAST_CACHE
        .try_write()
        .unwrap()
        .as_mut()
        .unwrap()
        .1 = Instant::now() - std::time::Duration::from_secs(AUTH_STATUS_FAST_CACHE_TTL_SECS);
    assert_eq!(usage(), serde_json::json!([]));
}

#[test]
fn auth_status_check_fast_ignores_expired_full_cache() {
    let _lock = crate::storage::lock_test_env();
    AuthStatus::invalidate_cache();

    let stale_status = AuthStatus {
        jcode: AuthState::Expired,
        ..Default::default()
    };
    let stale_when = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(
            AUTH_STATUS_CACHE_TTL_SECS + 1,
        ))
        .expect("stale cache timestamp");

    *AUTH_STATUS_CACHE.write().expect("auth cache lock") =
        Some((stale_status, stale_when, auth_cache_home_key()));
    *AUTH_STATUS_FAST_CACHE
        .write()
        .expect("fast auth cache lock") = None;

    let status = AuthStatus::check_fast();
    assert_ne!(
        status.jcode,
        AuthState::Expired,
        "check_fast must not reuse an expired full auth cache forever"
    );

    AuthStatus::invalidate_cache();
}
