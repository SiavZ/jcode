// Purpose: Exercise credential cache waits, deferred reload and failed exchanges against isolated accounts.
// Invariants: An external replacement wins over stale refresh work. Credential futures must fit the measured stack budget.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]

//! Purpose: Verify live OpenAI source, mode and capability updates across cache waits.

use super::*;
use jcode_base::auth::codex;

#[test]
fn credential_futures_fit_the_default_runtime_stack_budget() {
    let credentials = Arc::new(RwLock::new(CodexCredentials {
        access_token: "fixture-access".into(),
        refresh_token: "fixture-refresh".into(),
        id_token: None,
        account_id: None,
        expires_at: None,
    }));
    let pin = AccountPinSlot::default();
    let access = openai_access_token(&credentials, &pin);
    let refresh = force_refresh_openai_token(&credentials, &pin, "fixture-refresh");
    // Both futures are embedded in HTTP/WebSocket request futures on default Tokio stacks.
    for (name, bytes) in [
        ("access", std::mem::size_of_val(&access)),
        ("refresh", std::mem::size_of_val(&refresh)),
    ] {
        println!("OpenAI {name} future: {bytes} bytes");
        assert!(
            bytes <= 16 * 1024,
            "OpenAI {name} future grew to {bytes} bytes"
        );
    }
}

fn save(label: &str, token: &str) -> String {
    codex::upsert_account(codex::OpenAiAccount {
        record_id: None,
        label: label.into(),
        access_token: token.into(),
        refresh_token: format!("{token}-refresh"),
        id_token: None,
        account_id: Some(format!("{token}-workspace")),
        expires_at: Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
        email: None,
    })
    .unwrap()
}
fn provider(label: &str) -> OpenAIProvider {
    let creds = codex::load_credentials_for_account(label).unwrap();
    std::thread::spawn(move || OpenAIProvider::new(creds))
        .join()
        .unwrap()
}

#[tokio::test]
async fn cache_waiter_reads_disk_after_the_lock_and_preserves_full_external_source() {
    let _sandbox = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let label = save("work", "original");
    let source = codex::load_credentials_for_account(&label).unwrap();
    let cache = Arc::new(RwLock::new(source.clone()));
    let held = cache.write().await;
    let task = {
        let cache = Arc::clone(&cache);
        tokio::spawn(async move {
            sync_selected_credentials(
                OpenAICredentialMode::OAuth,
                &cache,
                &AccountPinSlot::default(),
            )
            .await
        })
    };
    tokio::task::yield_now().await;
    save(&label, "replacement");
    drop(held);
    task.await.unwrap().unwrap();
    assert_eq!(cache.read().await.access_token, "replacement");
    record_refreshed_from("locally-rotated", &source);
    let mut rotated = source.clone();
    rotated.access_token = "locally-rotated".into();
    adopt_stored(&mut rotated, source.clone());
    assert_eq!(rotated.access_token, "locally-rotated");
    let mut changed_source = source;
    changed_source.access_token = "external-new-access-same-grant".into();
    adopt_stored(&mut rotated, changed_source);
    assert_eq!(rotated.access_token, "external-new-access-same-grant");
}

#[tokio::test]
async fn deferred_reload_uses_latest_account_and_capabilities_and_keeps_api_mode() {
    let _sandbox = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let first = save("first", "first");
    let second = save("second", "second");
    let model = "gpt-6.1-sol";
    for (label, effort, tier) in [
        (&first, "xhigh", "ultrafast"),
        (&second, "medium", "priority"),
    ] {
        let creds = codex::load_credentials_for_account(label).unwrap();
        let mut catalog = jcode_base::provider::OpenAIModelCatalog::default();
        catalog.available_models.push(model.into());
        catalog
            .reasoning_efforts
            .insert(model.into(), vec![effort.into()]);
        catalog
            .service_tiers
            .insert(model.into(), vec![tier.into()]);
        jcode_base::provider::persist_openai_model_catalog_for_scope(
            &OpenAIProvider::catalog_scope_for(&creds),
            &catalog,
        );
    }
    codex::set_active_account(&first).unwrap();
    let session = provider(&first);
    *session.model.write().await = model.into();
    session.sync_credentials().await.unwrap();
    session.set_reasoning_effort("xhigh").unwrap();
    let held = session.credentials.read().await;
    session.reload_credentials_now();
    tokio::task::yield_now().await;
    codex::set_active_account(&second).unwrap();
    drop(held);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while session.credentials.read().await.access_token != "second" {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(session.available_efforts(), vec!["medium", "swarm"]);
    assert!(session.reasoning_effort().is_none());
    let previous_key = jcode_env::var_os("OPENAI_API_KEY");
    jcode_base::env::set_var("OPENAI_API_KEY", "fixture-api-mode");
    session
        .set_credential_mode(OpenAICredentialMode::ApiKey)
        .unwrap();
    session.sync_credentials().await.unwrap();
    assert_eq!(
        session.credentials.read().await.access_token,
        "fixture-api-mode"
    );
    match previous_key {
        Some(value) => jcode_base::env::set_var("OPENAI_API_KEY", value),
        None => jcode_base::env::remove_var("OPENAI_API_KEY"),
    }
    codex::set_active_account_override(None);
}

#[tokio::test]
async fn owned_refresh_reconciles_replacement_even_when_the_old_exchange_fails() {
    let _sandbox = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for failure in [false, true] {
        let label = save("work", "original");
        codex::set_active_account(&label).unwrap();
        let cache = Arc::new(RwLock::new(
            codex::load_credentials_for_account(&label).unwrap(),
        ));
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let task = {
            let cache = Arc::clone(&cache);
            tokio::spawn(async move {
                refresh_and_commit_openai_tokens(&cache, "original-refresh", async move {
                    ready.send(()).unwrap();
                    released.await.unwrap();
                    if failure {
                        anyhow::bail!("stale fixture refresh rejected");
                    }
                    Ok(oauth::OAuthTokens {
                        access_token: "old-result".into(),
                        refresh_token: "old-result-refresh".into(),
                        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
                        id_token: None,
                        scopes: Vec::new(),
                    })
                })
                .await
            })
        };
        waiting.await.unwrap();
        save(&label, "replacement");
        release.send(()).unwrap();
        assert_eq!(task.await.unwrap().unwrap(), "replacement");
        assert_eq!(cache.read().await.access_token, "replacement");
    }
    codex::set_active_account_override(None);
}
