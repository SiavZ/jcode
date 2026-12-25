// Purpose: Exercise login, rejection, rotation, logout, storage safety and lock contention on loopback.
// Invariants: Preserve omitted refresh tokens, prevent resurrection after logout and reject unsafe or corrupt store files.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_part_04_tests.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── external: reqwest [test]
// ├── external: std [test]
// └── external: tokio [test]

#[tokio::test(flavor = "current_thread")]
async fn localhost_full_login_pkce_callback_401_refresh_rotation_and_logout() {
    let sandbox = Sandbox::new();
    let fixture = Fixture::new(Options::default()).await;
    do_login(&fixture, true).await.unwrap();
    assert_eq!(fixture.state.lock().unwrap().code_exchanges, 1);
    let resource = fixture.resource();
    assert!(status(&resource).unwrap().logged_in);
    assert_eq!(
        access_token(&resource).await.unwrap().as_deref(),
        Some("access-0")
    );
    let rejected = http()
        .expect("loopback OAuth HTTP client")
        .post(&resource)
        .bearer_auth("access-0")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), reqwest::StatusCode::UNAUTHORIZED);
    let (left, right) = tokio::join!(
        token_after_unauthorized(&resource, Some("access-0")),
        token_after_unauthorized(&resource, Some("access-0")),
    );
    assert_eq!(left.unwrap().as_deref(), Some("access-1"));
    assert_eq!(right.unwrap().as_deref(), Some("access-1"));
    assert_eq!(
        fixture.state.lock().unwrap().refresh_count,
        1,
        "401 must force exactly one refresh despite future expiry"
    );
    assert_eq!(
        stored(&resource).unwrap().refresh_token.as_deref(),
        Some("refresh-1")
    );
    assert_eq!(
        http()
            .expect("loopback OAuth HTTP client")
            .post(&resource)
            .bearer_auth("access-1")
            .body("{}")
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let mut entry = stored(&resource).unwrap();
    entry.expires_at = Some(now_secs() - 100);
    seed(&resource, entry);
    assert_eq!(
        access_token(&resource).await.unwrap().as_deref(),
        Some("access-2")
    );
    assert_eq!(fixture.state.lock().unwrap().refresh_count, 2);
    assert_eq!(
        stored(&resource).unwrap().refresh_token.as_deref(),
        Some("refresh-2")
    );
    assert!(logout(&resource).unwrap());
    assert!(!logout(&resource).unwrap());
    assert_eq!(access_token(&resource).await.unwrap(), None);
    assert!(!status(&resource).unwrap().logged_in);
    let bytes = std::fs::read_to_string(sandbox.path()).unwrap();
    assert!(!bytes.contains("access-"));
    assert!(!bytes.contains("refresh-"));
    assert!(!sandbox.path().with_extension("bak").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [sandbox.path(), sandbox.path().with_extension("lock")] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            std::fs::metadata(sandbox.temp.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn localhost_well_known_fallback_and_oidc_path_append() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        no_challenge: true,
        oidc_append_only: true,
        ..Default::default()
    })
    .await;
    do_login(&fixture, false).await.unwrap();
    let state = fixture.state.lock().unwrap();
    let paths = state
        .requests
        .iter()
        .map(|(_, target, _)| target.as_str())
        .collect::<Vec<_>>();
    let expected = [
        "/mcp",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server/tenant",
        "/.well-known/openid-configuration/tenant",
        "/tenant/.well-known/openid-configuration",
        "/register",
    ];
    assert_eq!(&paths[..expected.len()], &expected);
    assert_eq!(
        stored(&fixture.resource()).unwrap().scope.as_deref(),
        Some("read")
    );
    let authorize = state
        .requests
        .iter()
        .find(|(_, target, _)| target.starts_with("/authorize?"))
        .unwrap();
    assert!(authorize.1.contains("scope=metadata-scope"));
    assert!(!authorize.1.contains("excessive-global-scope"));
}

#[tokio::test(flavor = "current_thread")]
async fn localhost_metadata_mismatches_fail_before_registration() {
    for options in [
        Options {
            wrong_resource: true,
            ..Default::default()
        },
        Options {
            wrong_issuer: true,
            ..Default::default()
        },
        Options {
            plain_pkce: true,
            ..Default::default()
        },
        Options {
            no_metadata: true,
            ..Default::default()
        },
    ] {
        let fixture = Fixture::new(options).await;
        assert!(discover(&fixture.resource()).await.is_err());
        assert!(
            !fixture
                .state
                .lock()
                .unwrap()
                .requests
                .iter()
                .any(|(_, target, _)| target == "/register")
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn localhost_redirects_and_provider_errors_do_not_leak_credentials() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        metadata_redirect: true,
        ..Default::default()
    })
    .await;
    assert!(discover(&fixture.resource()).await.is_err());
    assert!(
        !fixture
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|(_, target, _)| target.starts_with("/credential-sink"))
    );
    for options in [
        Options {
            token_redirect: true,
            ..Default::default()
        },
        Options {
            token_error: true,
            ..Default::default()
        },
        Options {
            invalid_token: true,
            ..Default::default()
        },
    ] {
        let fixture = Fixture::new(options).await;
        fixture.seed(false);
        let error = token_after_unauthorized(&fixture.resource(), Some("access-0"))
            .await
            .unwrap_err();
        let text = format!("{error:#}");
        for secret in ["REFLECTED-SECRET", "refresh-0", "client-secret"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert_eq!(
            stored(&fixture.resource()).unwrap().access_token.as_deref(),
            Some("access-0")
        );
        assert!(
            !fixture
                .state
                .lock()
                .unwrap()
                .requests
                .iter()
                .any(|(_, target, _)| target.starts_with("/credential-sink"))
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn refresh_preserves_omitted_refresh_token_and_never_retries_same_rejected_token() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        no_new_refresh_token: true,
        ..Default::default()
    })
    .await;
    fixture.seed(false);
    assert_eq!(
        token_after_unauthorized(&fixture.resource(), Some("access-0"))
            .await
            .unwrap()
            .as_deref(),
        Some("access-1")
    );
    assert_eq!(
        stored(&fixture.resource())
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("refresh-0")
    );
    assert_eq!(
        token_after_unauthorized(&fixture.resource(), Some("access-1"))
            .await
            .unwrap()
            .as_deref(),
        Some("access-2")
    );
    let fixture = Fixture::new(Options {
        same_access_token: true,
        ..Default::default()
    })
    .await;
    fixture.seed(false);
    assert_eq!(
        token_after_unauthorized(&fixture.resource(), Some("access-0"))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test(flavor = "current_thread")]
async fn expired_unrefreshable_token_is_not_returned_and_new_login_is_picked_up() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options::default()).await;
    let resource = fixture.resource();
    let mut entry = fixture.entry(true);
    entry.refresh_token = None;
    seed(&resource, entry);
    assert_eq!(access_token(&resource).await.unwrap(), None);
    assert_eq!(
        token_after_unauthorized(&resource, Some("access-0"))
            .await
            .unwrap(),
        None
    );
    let mut entry = fixture.entry(false);
    entry.access_token = Some("new-login-token".into());
    seed(&resource, entry);
    assert_eq!(
        token_after_unauthorized(&resource, Some("access-0"))
            .await
            .unwrap()
            .as_deref(),
        Some("new-login-token")
    );
    assert_eq!(fixture.state.lock().unwrap().refresh_count, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn logout_during_refresh_does_not_block_or_resurrect_credentials() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        delay_refresh: true,
        ..Default::default()
    })
    .await;
    fixture.seed(false);
    let resource = fixture.resource();
    let refresh_resource = resource.clone();
    let refresh =
        tokio::spawn(
            async move { token_after_unauthorized(&refresh_resource, Some("access-0")).await },
        );
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.lock().unwrap().refresh_count == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        logout(&resource).unwrap(),
        "store transaction lock must not span network I/O"
    );
    assert_eq!(refresh.await.unwrap().unwrap(), None);
    assert!(stored(&resource).is_none());
    assert!(!status(&resource).unwrap().logged_in);
}

#[tokio::test(flavor = "current_thread")]
async fn newer_login_during_refresh_is_not_overwritten() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        delay_refresh: true,
        ..Default::default()
    })
    .await;
    fixture.seed(false);
    let resource = fixture.resource();
    let refresh_resource = resource.clone();
    let refresh =
        tokio::spawn(
            async move { token_after_unauthorized(&refresh_resource, Some("access-0")).await },
        );
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.lock().unwrap().refresh_count == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut newer = fixture.entry(false);
    newer.access_token = Some("new-login-access".into());
    newer.refresh_token = Some("new-login-refresh".into());
    seed(&resource, newer);
    assert_eq!(
        refresh.await.unwrap().unwrap().as_deref(),
        Some("new-login-access")
    );
    assert_eq!(
        stored(&resource).unwrap().refresh_token.as_deref(),
        Some("new-login-refresh")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn exact_validated_metadata_resource_is_preserved_in_grants() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        metadata_trailing_slash: true,
        ..Default::default()
    })
    .await;
    do_login(&fixture, false).await.unwrap();
    assert_eq!(
        stored(&fixture.resource()).unwrap().resource,
        Some(format!("{}/mcp/", fixture.origin))
    );
    assert_eq!(
        token_after_unauthorized(&fixture.resource(), Some("access-0"))
            .await
            .unwrap()
            .as_deref(),
        Some("access-1")
    );
}

#[test]
fn corrupt_store_is_not_silently_overwritten_or_exposed() {
    let sandbox = Sandbox::new();
    let bytes = b"{malformed TOP-SECRET";
    std::fs::write(sandbox.path(), bytes).unwrap();
    let error = logout("https://mcp.example/mcp").unwrap_err();
    assert!(!format!("{error:#}").contains("TOP-SECRET"));
    assert_eq!(std::fs::read(sandbox.path()).unwrap(), bytes);
    assert!(status("https://mcp.example/mcp").is_err());
}

#[cfg(unix)]
#[test]
fn store_rejects_symlinks_hardlinks_and_repairs_legacy_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let sandbox = Sandbox::new();
    let target = sandbox.temp.path().join("target");
    std::fs::write(&target, b"{\"version\":1,\"servers\":{}}").unwrap();
    symlink(&target, sandbox.path()).unwrap();
    assert!(load_store().is_err());
    std::fs::remove_file(sandbox.path()).unwrap();
    std::fs::hard_link(&target, sandbox.path()).unwrap();
    assert!(load_store().is_err());
    std::fs::remove_file(sandbox.path()).unwrap();
    std::fs::rename(&target, sandbox.path()).unwrap();
    std::fs::set_permissions(sandbox.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(load_store().is_ok());
    assert_eq!(
        std::fs::metadata(sandbox.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    symlink(sandbox.path(), sandbox.path().with_extension("lock")).unwrap();
    assert!(logout("https://mcp.example").is_err());
}

#[tokio::test(flavor = "current_thread")]
async fn cross_process_lock_contends_and_releases_without_blocking_runtime() {
    let sandbox = Sandbox::new();
    let first = open_store_lock(&sandbox.path()).unwrap();
    first.try_lock().unwrap();
    let second = open_store_lock(&sandbox.path()).unwrap();
    assert!(matches!(second.try_lock(), Err(TryLockError::WouldBlock)));
    assert!(logout("https://mcp.example").is_err());
    let path = sandbox.path();
    let pending = lock_store(&path);
    tokio::pin!(pending);
    tokio::select! {
        result = &mut pending => panic!("unexpected lock acquisition: {}", result.is_ok()),
        _ = tokio::time::sleep(Duration::from_millis(30)) => (),
    }
    drop(first);
    let acquired = tokio::time::timeout(Duration::from_secs(20), pending)
        .await
        .unwrap()
        .unwrap();
    drop(acquired);
    // Waits: a child another test is starting may hold a copy until its exec.
    second.lock().unwrap();
}
