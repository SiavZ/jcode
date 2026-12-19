// Purpose: Pause a legacy refresh during a server-specific login and check both accounts.
// Invariants: Use the newly selected account while retaining the rotated shared grant for its remaining consumers.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/resource.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
#[tokio::test(flavor = "current_thread")]
async fn server_login_supersedes_legacy_refresh_waiting_for_lock() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options::default()).await;
    let resource = fixture.resource();
    let mut legacy = fixture.entry(false);
    legacy.access_token = Some("previous-account".into());
    seed(&resource, legacy);
    let guard = lock_refresh(&store_path().unwrap(), &canonical_resource(&resource))
        .await
        .unwrap();
    let target = Target::server("site-a", &resource);
    let mut refresh = Box::pin(token_after_unauthorized_for(
        target,
        Some("previous-account"),
    ));
    assert!(futures::poll!(&mut refresh).is_pending());
    do_server_login(&fixture, "site-a", &LoginOptions::default())
        .await
        .unwrap();
    let current = stored_for(target).unwrap();
    drop(guard);
    let token = tokio::time::timeout(Duration::from_secs(2), refresh)
        .await
        .unwrap()
        .unwrap();
    assert!(token == current.access_token, "must use the new account");
    assert_eq!(fixture.state.lock().unwrap().refresh_count, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn server_login_supersedes_legacy_refresh_response() {
    let _sandbox = Sandbox::new();
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let fixture = Fixture::new(Options {
        refresh_barrier: Some(barrier.clone()),
        ..Default::default()
    })
    .await;
    fixture.seed(true);
    let resource = fixture.resource();
    let target = Target::server("site-a", &resource);
    let mut refresh = Box::pin(access_token_for(target));
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::select! {
            _ = barrier.wait() => (),
            _ = &mut refresh => panic!("refresh must await the token response"),
        }
    })
    .await
    .unwrap();
    do_server_login(&fixture, "site-a", &LoginOptions::default())
        .await
        .unwrap();
    let current = stored_for(target).unwrap();
    let (token, _) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(&mut refresh, barrier.wait())
    })
    .await
    .unwrap();
    assert!(
        token.unwrap() == current.access_token,
        "must use the new account"
    );
    assert!(
        stored_for(target).unwrap() == current,
        "must preserve new login"
    );
    assert_eq!(fixture.state.lock().unwrap().refresh_count, 1);
    let other = Target::server("site-b", &resource);
    let shared = stored_for(other).unwrap();
    assert!(
        shared.refresh_token.as_deref() == Some("refresh-1"),
        "must persist rotated shared credentials for other legacy consumers"
    );
    assert!(
        access_token_for(other).await.unwrap() == shared.access_token,
        "other consumers must reuse the refreshed shared account"
    );
    let (token, _) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            token_after_unauthorized_for(other, shared.access_token.as_deref()),
            async {
                barrier.wait().await;
                barrier.wait().await;
            }
        )
    })
    .await
    .unwrap();
    assert!(token.unwrap().as_deref() == Some("access-2"));
    assert_eq!(fixture.state.lock().unwrap().refresh_count, 2);
    assert!(stored_for(target).unwrap() == current);
}
