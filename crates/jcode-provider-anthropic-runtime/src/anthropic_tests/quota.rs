// Purpose: Simulate near and far resets, held retries and distinct pinned bearer requests.
// Invariants: Check actual transmitted tokens and keep long quota waits out of the retry loop.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: reqwest [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

/// A turn held on account A's usage limit is sleeping out the 60 s
/// Retry-After cap when the user swaps to account B. The retry must wake as
/// soon as the credential changes and finish on B, not after the full sleep.
pub(super) async fn assert_wake_on_swap(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);
    let (url, seen) = spawn_fake_messages_api(60).await;
    let _url = OAuthUrlOverride::set(&url);

    let label = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "token-A-LIMITED",
        "refresh-A",
    ))
    .unwrap();
    let provider = AnthropicProvider::new();
    let mut rx = start_oauth_stream(&provider).await;

    // Let the first attempt hit the 429 and enter the retry sleep.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while seen.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no first request");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    // Same-label relogin to account B, announced like every auth path does.
    let swapped_at = std::time::Instant::now();
    jcode_base::auth::claude::upsert_account(oauth_account(&label, "token-B-HEALTHY", "refresh-B"))
        .unwrap();
    jcode_base::auth::AuthStatus::invalidate_cache();

    let (text, error) =
        tokio::time::timeout(std::time::Duration::from_secs(10), drain_stream(&mut rx))
            .await
            .expect("held retry must not sleep out the 60 s Retry-After after a swap");
    assert_eq!(error, None);
    assert_eq!(text, "hi from B");
    assert!(swapped_at.elapsed() < std::time::Duration::from_secs(5));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen, vec!["token-A-LIMITED", "token-B-HEALTHY"]);
}

/// A subscription usage limit that resets hours from now is doomed on this
/// account. Without a credential change, fail fast with the reset time (so
/// the client can hold the turn and resend on a swap) instead of burning two
/// minutes of capped Retry-After sleeps against the same token.
pub(super) async fn assert_far_reset(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);
    let reset_in = 3 * 3600 + 17 * 60;
    let (url, seen) = spawn_fake_messages_api(reset_in).await;
    let _url = OAuthUrlOverride::set(&url);

    jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "token-A-LIMITED",
        "refresh-A",
    ))
    .unwrap();
    let provider = AnthropicProvider::new();
    let started = std::time::Instant::now();
    let mut rx = start_oauth_stream(&provider).await;

    let (_, error) =
        tokio::time::timeout(std::time::Duration::from_secs(10), drain_stream(&mut rx))
            .await
            .expect("a usage limit resetting hours away must fail fast");
    let error = error.expect("usage limit must surface as an error");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "no doomed retries on the same token"
    );
    assert!(error.contains("429"), "{error}");
    // The TUI hold logic parses "resets in 3h 17m" (unit-suffixed, < 1 day).
    let lower = error.to_lowercase();
    assert!(
        lower.contains("resets in 3h 1"),
        "reset time missing: {error}"
    );
}

/// Two sessions (forks) pinned to different accounts send different bearers
/// at the same time, and neither changes the stored default.
pub(super) async fn assert_pinned_bearers(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);
    let (url, seen) = spawn_fake_messages_api(60).await;
    let _url = OAuthUrlOverride::set(&url);
    let (_otter, fox) = seed_two_pinnable_claude_accounts();

    let window_a = AnthropicProvider::new();
    let window_b = window_a.fork_concrete();
    window_b
        .set_account_pin(AccountProviderKind::Claude, Some(fox.clone()))
        .unwrap();

    let mut rx_a = start_oauth_stream(&window_a).await;
    let mut rx_b = start_oauth_stream(&window_b).await;
    let (a, b) = tokio::join!(drain_stream(&mut rx_a), drain_stream(&mut rx_b));
    assert_eq!(a.1, None);
    assert_eq!(b.1, None);

    let mut seen = seen.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, vec!["token-fox", "token-otter"]);
    assert_eq!(
        window_b
            .resolved_account_label(AccountProviderKind::Claude)
            .as_deref(),
        Some("claude-fox")
    );
    assert_eq!(
        window_a
            .resolved_account_label(AccountProviderKind::Claude)
            .as_deref(),
        Some("claude-otter")
    );
    assert_eq!(
        jcode_base::auth::claude::default_account_label().as_deref(),
        Some("claude-otter"),
        "pinning one window must not change the default"
    );
    // A fork copies the pin value but not the slot.
    let fork_of_b = window_b.fork_concrete();
    assert_eq!(
        fork_of_b.account_pin(AccountProviderKind::Claude),
        Some(fox)
    );
    fork_of_b
        .set_account_pin(AccountProviderKind::Claude, None)
        .unwrap();
    assert!(window_b.account_pin(AccountProviderKind::Claude).is_some());
}

pub(super) fn assert_retry_headers(mut headers: HeaderMap, now: i64) {
    headers.insert("retry-after", HeaderValue::from_static("7"));
    let short = anthropic_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &headers,
        "rate_limit_error",
    );
    assert!(short.downcast_ref::<UsageLimitExhausted>().is_none());
    assert_eq!(
        jcode_provider_core::retry_after::retry_after_from_error(&short).map(|d| d.as_secs() <= 7),
        Some(true),
        "ordinary 429 keeps its Retry-After hint"
    );

    // Unified limit that resets within the retry window stays retryable.
    headers.insert(
        "anthropic-ratelimit-unified-status",
        HeaderValue::from_static("rejected"),
    );
    headers.insert(
        "anthropic-ratelimit-unified-reset",
        HeaderValue::from_str(&(now + 30).to_string()).unwrap(),
    );
    let near = anthropic_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &headers,
        "rate_limit_error",
    );
    assert!(near.downcast_ref::<UsageLimitExhausted>().is_none());

    headers.insert(
        "anthropic-ratelimit-unified-reset",
        HeaderValue::from_str(&(now + 5 * 3600 + 60).to_string()).unwrap(),
    );
    let far = anthropic_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &headers,
        "rate_limit_error",
    );
    assert!(far.downcast_ref::<UsageLimitExhausted>().is_some());
    assert!(far.to_string().contains("resets in 5h"), "{far}");

    // Account failover detects exhaustion through the stable marker only.
    let far_limit = jcode_provider_core::classify_account_usage_limit(&format!("{far:#}"))
        .expect("far usage limit must carry the account-usage-limit marker");
    let resets_at = far_limit.resets_at.expect("marker carries resets_at");
    assert!((resets_at - (now + 5 * 3600 + 60)).abs() <= 2, "{far}");
    assert_eq!(
        jcode_provider_core::classify_account_usage_limit(&format!("{near:#}")),
        None,
        "a reset within 120 s is a short 429, not exhaustion"
    );
    assert_eq!(
        jcode_provider_core::classify_account_usage_limit(&format!("{short:#}")),
        None,
        "a plain retry-after 429 is not exhaustion"
    );

    // No unified headers, but the body names a usage limit.
    let body_only = anthropic_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &HeaderMap::new(),
        "You have reached your usage limit",
    );
    assert!(body_only.downcast_ref::<UsageLimitExhausted>().is_some());
    assert_eq!(
        jcode_provider_core::classify_account_usage_limit(&format!("{body_only:#}")),
        Some(jcode_provider_core::AccountUsageLimit { resets_at: None })
    );

    // Other statuses are untouched.
    let server = anthropic_status_error(
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        &headers,
        "overloaded",
    );
    assert!(server.downcast_ref::<UsageLimitExhausted>().is_none());
}

/// The daemon reports this runtime's serving login as
/// `provider_oauth_account_label`; the info panel matches the per-account
/// usage snapshot against it. An unpinned window must still name the login
/// it serves, or the selected account's 5-hour/weekly limits never render.
pub(super) fn assert_serving_label(temp_root: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", temp_root);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);
    let (otter, _fox) = seed_two_pinnable_claude_accounts();

    // Unpinned window serves the stored default and still reports it.
    let window = AnthropicProvider::new();
    assert_eq!(
        window.serving_oauth_account_label().as_deref(),
        Some(otter.label.as_str()),
        "unpinned OAuth session must attribute usage to the login it serves"
    );

    // An explicit pin wins over the default.
    window
        .set_account_pin(AccountProviderKind::Claude, Some(otter.clone()))
        .unwrap();
    assert_eq!(
        window.serving_oauth_account_label().as_deref(),
        Some(otter.label.as_str())
    );
}

pub(super) fn serving_home() -> std::path::PathBuf {
    // TMPDIR in some dev environments lives under ~/.jcode/scratch, which the
    // storage guard treats as the real home. Use a temp dir outside of it.
    let temp_root = std::path::Path::new("/tmp")
        .join(format!("jcode-serving-label-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root).unwrap();
    temp_root
}
