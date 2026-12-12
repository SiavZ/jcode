//! Purpose: keep headless and REPL cloud intent away from local account/provider initialization.
use super::*;

#[test]
fn gateway_initializers_require_grants_preserve_exact_native_routes_and_reject_other_routes() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _tenant = jcode_env::EnvVarGuard::set(
        crate::serverless_client::SERVERLESS_TENANT_ENV,
        "test-tenant",
    );
    let auth_path = home.root().join("auth.json");
    std::fs::write(&auth_path, "malformed-local-auth").unwrap();
    crate::env::set_var(
        crate::serverless_client::SERVERLESS_RUNTIME_ENV,
        "serverless",
    );
    crate::env::set_var(
        crate::serverless_client::SERVERLESS_URL_ENV,
        "http://127.0.0.1:1",
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for mode in 0..3 {
                let initialize = |model| async move {
                    match mode {
                        0 => {
                            init_provider_for_run(
                                &ProviderChoice::Auto,
                                model,
                                false,
                                &Default::default(),
                            )
                            .await
                        }
                        1 => init_provider_for_serve(&ProviderChoice::Auto, model).await,
                        _ => init_provider_quiet(&ProviderChoice::Auto, model).await,
                    }
                };
                crate::env::remove_var(crate::serverless_client::SERVERLESS_GRANT_ENV);
                let error = initialize(None)
                    .await
                    .err()
                    .expect("missing cloud grant must fail");
                assert!(
                    error
                        .to_string()
                        .contains("refusing local provider initialization")
                );
                crate::env::set_var(
                    crate::serverless_client::SERVERLESS_GRANT_ENV,
                    "fixture-grant",
                );
                let gateway = initialize(None).await.unwrap();
                assert_eq!(gateway.name(), "serverless");
                assert!(gateway.available_models_for_switching().is_empty());
                let native = initialize(Some("claude-oauth@WORK:future-gateway-model"))
                    .await
                    .unwrap();
                assert_eq!(native.model(), "future-gateway-model");
                assert_eq!(
                    native.active_route_api_method().as_deref(),
                    Some("claude-oauth@WORK")
                );
                let raw = "unsupported-provider:future-gateway-model";
                let error = initialize(Some(raw))
                    .await
                    .err()
                    .expect("unsupported gateway runtime must fail without local fallback");
                assert!(error.to_string().contains(raw));
                assert!(
                    error
                        .to_string()
                        .contains("no local provider was initialized")
                );
            }
        });
    assert_eq!(
        std::fs::read_to_string(auth_path).unwrap(),
        "malformed-local-auth"
    );
}

#[test]
fn serverless_repl_dispatch_requires_gateway_grant_even_with_matching_local_accounts() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            use clap::Parser;
            let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    for local_accounts in [false, true] {
                        if local_accounts {
                            let label = crate::auth::claude::upsert_account(
                                crate::auth::claude::AnthropicAccount {
                                    record_id: None,
                                    label: "WORK".into(),
                                    access: "fixture-access".into(),
                                    refresh: "fixture-refresh".into(),
                                    expires: i64::MAX,
                                    email: Some("work@example.test".into()),
                                    subscription_type: None,
                                    scopes: Vec::new(),
                                },
                            )
                            .unwrap();
                            if label != "WORK" {
                                crate::auth::claude::rename_account(&label, "WORK").unwrap();
                            }
                        }
                        for family in ["claude", "openai"] {
                            let raw = format!("{family}-oauth@WORK:future-gateway-model");
                            let mut args = crate::cli::args::Args::try_parse_from([
                                "jcode",
                                "--no-update",
                                "--serverless",
                                "--model",
                                &raw,
                                "repl",
                            ])
                            .unwrap();
                            args.socket = Some(
                                home.root()
                                    .join("unused.sock")
                                    .to_string_lossy()
                                    .into_owned(),
                            );
                            assert!(
                                crate::cli::startup_accounts::prepare(&mut args)
                                    .unwrap()
                                    .is_empty()
                            );
                            assert_eq!(args.model.as_deref(), Some(raw.as_str()));
                            let error = crate::cli::dispatch::run_main(args).await.unwrap_err();
                            assert!(
                                error
                                    .to_string()
                                    .contains("refusing local provider initialization"),
                                "{error:#}"
                            );
                        }
                    }
                });
        })
        .unwrap()
        .join()
        .unwrap();
}
