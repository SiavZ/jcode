// Purpose: Switch Claude accounts between Messages attempts and inspect the next bearer.
// Invariants: Re-resolve the changed pin before issuing the retry.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

/// A turn retrying otter's short throttle is waiting when this window is
/// pinned to fox. The retry must wake and finish on fox.
#[tokio::test]
async fn anthropic_retry_after_pin_change_uses_new_account() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);
    let (url, seen) = spawn_fake_messages_api(3).await;
    let _url = OAuthUrlOverride::set(&url);

    let mut otter = oauth_account("claude-1", "token-otter-LIMITED", "refresh-otter");
    otter.email = Some("otter@example.com".to_string());
    let mut fox = oauth_account("claude-2", "token-fox-HEALTHY", "refresh-fox");
    fox.email = Some("fox@example.com".to_string());
    let otter_label = jcode_base::auth::claude::upsert_account(otter).unwrap();
    let fox_label = jcode_base::auth::claude::upsert_account(fox).unwrap();
    jcode_base::auth::claude::set_active_account(&otter_label).unwrap();
    jcode_base::auth::claude::set_active_account_override(None);
    let fox_pin = jcode_base::auth::claude::pin_for_label(&fox_label).unwrap();

    let provider = AnthropicProvider::new();
    let mut rx = start_oauth_stream(&provider).await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while seen.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no first request");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let pinned_at = std::time::Instant::now();
    provider
        .set_account_pin(AccountProviderKind::Claude, Some(fox_pin))
        .unwrap();

    let (text, error) =
        tokio::time::timeout(std::time::Duration::from_secs(10), drain_stream(&mut rx))
            .await
            .expect("the held retry must wake on a pin change");
    assert_eq!(error, None);
    assert_eq!(text, "hi from B");
    assert!(pinned_at.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(
        seen.lock().unwrap().clone(),
        vec!["token-otter-LIMITED", "token-fox-HEALTHY"]
    );
    assert_eq!(
        jcode_base::auth::claude::default_account_label().as_deref(),
        Some("claude-otter")
    );
}
