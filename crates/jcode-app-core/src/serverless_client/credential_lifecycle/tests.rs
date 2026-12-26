// Purpose: Check concurrent renewal, cooldown, expiry and snapshot identity with scripted exchanges.
// Invariants: Retain a usable grant during transient failures and never substitute a changed account.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/credential_lifecycle/tests.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── external: anyhow [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
fn exchange(tenant: &str) -> GrantExchange {
    GrantExchange {
        tenant_id: tenant.into(),
        provider: "openai".into(),
        grant: format!("{tenant}:openai:{}.signature", now_unix_s() + 3600),
        expires_in: 3600,
        imported_providers: 0,
        stored_providers: vec![],
    }
}

#[tokio::test]
async fn provider_switch_requires_its_own_grant_for_the_original_tenant() -> Result<()> {
    let primary = exchange("tenant").grant;
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        primary.clone(),
        "openai".into(),
        "tenant".into(),
    );
    let fork = lifecycle.clone();
    let alternate = |tenant: &str| GrantExchange {
        provider: "anthropic".into(),
        grant: format!("{tenant}:anthropic:{}.signature", now_unix_s() + 3600),
        ..exchange(tenant)
    };
    assert!(
        fork.grant_with("anthropic", || async { Ok(alternate("other")) })
            .await
            .is_err()
    );
    let next = fork.grant_with("anthropic", || async {
        // Renewal must not lock out a different provider.
        assert_eq!(lifecycle.grant("openai").await?, primary);
        Ok(alternate("tenant"))
    });
    let next = tokio::time::timeout(Duration::from_secs(180), next).await??;
    assert!(next.starts_with("tenant:anthropic:"));
    assert_eq!(lifecycle.grant("anthropic").await?, next);
    assert_eq!(fork.grant("openai").await?, primary);
    Ok(())
}

#[tokio::test]
async fn concurrent_clones_renew_once() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for _ in 0..16 {
        let lifecycle = lifecycle.clone();
        let calls = calls.clone();
        tasks.push(tokio::spawn(async move {
            lifecycle
                .grant_with("openai", || async {
                    calls.fetch_add(1, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                    Ok(exchange("tenant"))
                })
                .await
                .unwrap()
        }));
    }
    for task in tasks {
        assert!(task.await.unwrap().contains("signature"));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn changed_identity_does_not_replace_existing_grant() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    assert!(
        lifecycle
            .grant_with("openai", || async { Ok(exchange("other")) })
            .await
            .is_err()
    );
    assert_eq!(
        lifecycle.current("openai").lock().await.token,
        "tenant:openai:1.signature"
    );
}
#[tokio::test]
async fn transient_failure_preserves_valid_grant_and_backs_off() {
    let token = format!("tenant:openai:{}.signature", now_unix_s() + 30);
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        token.clone(),
        "openai".into(),
        "tenant".into(),
    );
    assert_eq!(
        lifecycle
            .grant_with("openai", || async {
                anyhow::bail!("private upstream error")
            })
            .await
            .unwrap(),
        token
    );
    assert_eq!(
        lifecycle
            .grant_with("openai", || async { panic!("must back off") })
            .await
            .unwrap(),
        token
    );
}
#[test]
fn expiry_requires_a_matching_tenant_and_provider() {
    let scoped = |token| expiry(token, "tenant", "openai");
    assert_eq!(scoped("tenant:openai:123.signature"), Some(123));
    assert_eq!(scoped("bad"), None);
    assert_eq!(scoped("tenant:openai:bad.signature"), None);
    assert_eq!(scoped("other:openai:123.signature"), None);
    assert_eq!(scoped("tenant:anthropic:123.signature"), None);
}
#[test]
fn metadata_only_follows_exact_uploaded_oauth_identity() {
    let routing = serde_json::from_value(serde_json::json!({
        "version":1,"failover_enabled":true,"routes":[
            {"slot":"anthropic","account_key":"claude:a","provider":"anthropic"},
            {"slot":"anthropic#2","account_key":"claude:b","provider":"anthropic"},
            {"slot":"anthropic#3","account_key":"anthropic-api","provider":"anthropic"}
        ]
    }))
    .unwrap();
    let credentials = HashMap::from([
        ("anthropic".into(), "current-a".into()),
        ("anthropic#2".into(), "stale-b".into()),
        ("anthropic#3".into(), "api-key".into()),
    ]);
    let metadata = collect_oauth_with(&credentials, &routing, |kind, label| {
        assert_eq!(kind, "claude");
        Some((
            format!("current-{label}"),
            format!("refresh-{label}"),
            123_000,
            None,
            None,
        ))
    });
    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata["anthropic"]["refresh_token"], "refresh-a");
    assert_eq!(metadata["anthropic"]["expires_at_unix_ms"], 123_000);
}

#[test]
fn openai_identity_metadata_is_bound_to_uploaded_access_token() {
    let routing = serde_json::from_value(serde_json::json!({
        "version":1,"routes":[{"slot":"openai","account_key":"openai:work","provider":"openai"}]
    }))
    .unwrap();
    let credentials = HashMap::from([("openai".into(), "selected-access".into())]);
    let metadata = collect_oauth_with(&credentials, &routing, |kind, label| {
        assert_eq!((kind, label), ("openai", "work"));
        Some((
            "selected-access".into(),
            "selected-refresh".into(),
            123_000,
            Some("selected-account".into()),
            Some("selected-id".into()),
        ))
    });
    assert_eq!(metadata["openai"]["account_id"], "selected-account");
    assert_eq!(metadata["openai"]["id_token"], "selected-id");
}
#[tokio::test]
async fn expired_grant_recovers_from_connect_failure() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    let attempts = AtomicUsize::new(0);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let token = lifecycle
        .grant_with("openai", || async {
            if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                client
                    .get("http://127.0.0.1:0")
                    .send()
                    .await
                    .context("connect")?;
            }
            Ok(exchange("tenant"))
        })
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert!(expiry(&token, "tenant", "openai").unwrap() > now_unix_s());
}

#[tokio::test]
async fn expired_offline_failure_remains_recoverable_during_cooldown() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let error = lifecycle
        .grant_with("openai", || async {
            client
                .get("http://127.0.0.1:0/?token=canary")
                .send()
                .await
                .context("private canary")?;
            unreachable!()
        })
        .await
        .unwrap_err();
    let cooldown = lifecycle
        .grant_with("openai", || async { panic!("must back off") })
        .await
        .unwrap_err();
    for err in [error, cooldown] {
        assert!(crate::network_retry::classify_network_interruption(err.as_ref()).is_some());
        assert_eq!(
            format!("{err:#}"),
            "Serverless grant renewal unavailable: connection error"
        );
    }
}

#[tokio::test]
async fn renewal_forwards_transient_status_not_account_rejection_or_private_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for (status, retryable) in [(503, true), (401, false), (403, false), (429, false)] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway = format!("http://{}", listener.local_addr().unwrap());
        let lifecycle = GrantLifecycle::new(
            gateway.clone(),
            "tenant:openai:1.signature".into(),
            "openai".into(),
            "tenant".into(),
        );
        let server = async {
            let (mut peer, _) = listener.accept().await.unwrap();
            let mut buf = [0; 4096];
            let size = peer.read(&mut buf).await.unwrap();
            assert!(buf[..size].starts_with(b"POST /v1/auth/exchange "));
            let body = "connection error: private canary";
            peer.write_all(format!("HTTP/1.1 {status} Rejected\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        };
        let renew = lifecycle.grant_with("openai", || {
            exchange_grant(&gateway, "fake-token", "openai", HashMap::new())
        });
        let ((), result) = tokio::join!(server, renew);
        let cooldown = lifecycle
            .grant_with("openai", || async {
                panic!("should not exchange during cooldown")
            })
            .await;
        for err in [result.unwrap_err(), cooldown.unwrap_err()] {
            assert_eq!(
                crate::network_retry::classify_network_interruption(err.as_ref()).is_some(),
                retryable
            );
            assert_eq!(err.is::<io::Error>(), retryable);
            assert!(!format!("{err:#}").contains("canary"));
        }
    }
}

#[tokio::test]
async fn expired_failure_never_returns_stale_grant() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    let error = lifecycle
        .grant_with("openai", || async {
            anyhow::bail!("auth exchange failed (401): connection error canary")
        })
        .await
        .unwrap_err();
    let cooldown = lifecycle
        .grant_with("openai", || async { panic!("must back off") })
        .await
        .unwrap_err();
    for err in [error, cooldown] {
        assert!(crate::network_retry::classify_network_interruption(err.as_ref()).is_none());
        assert_eq!(format!("{err:#}"), "Serverless grant renewal unavailable");
    }
}

#[tokio::test]
async fn fresh_grant_never_requires_local_login_or_network() {
    let token = exchange("tenant").grant;
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        token.clone(),
        "openai".into(),
        "tenant".into(),
    );
    assert_eq!(
        lifecycle
            .grant_with("openai", || async { panic!("must not renew") })
            .await
            .unwrap(),
        token
    );
}

#[tokio::test]
async fn changed_provider_is_rejected_without_replacing_grant() {
    let lifecycle = GrantLifecycle::new(
        "unused".into(),
        "tenant:openai:1.signature".into(),
        "openai".into(),
        "tenant".into(),
    );
    assert!(
        lifecycle
            .grant_with("openai", || async {
                let mut next = exchange("tenant");
                next.provider = "anthropic".into();
                Ok(next)
            })
            .await
            .is_err()
    );
    assert_eq!(
        lifecycle.current("openai").lock().await.token,
        "tenant:openai:1.signature"
    );
}
