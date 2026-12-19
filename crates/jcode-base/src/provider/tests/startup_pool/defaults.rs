// Purpose: Check named, metered and automatic defaults against ready pool members and future model catalogs.
// Invariants: Do not rewrite stored login defaults or replace explicitly configured models when ranking fresh sessions.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn startup_pool_api_default_spellings_preserve_credential_pins() {
    for (model, hint) in [
        ("openai-api:gpt-5.5", Some("openai")),
        ("gpt-5.5", Some("openai-api")),
        ("gpt-5.5", Some("openai-api-key")),
        ("claude-api:claude-opus-4-6", Some("claude")),
        ("claude-opus-4-6", Some("anthropic-api-key")),
    ] {
        with_clean_provider_test_env(|| {
            let runtime = enter_test_runtime();
            let _guard = runtime.enter();
            let pool = startup_pool_fixture();
            crate::env::set_var("ANTHROPIC_API_KEY", "sk-anthropic-test");
            crate::config::Config::set_default_model(Some(model), hint).unwrap();
            pool.save().unwrap();
            let before = crate::config::Config::load().provider;
            let router = MultiProvider::new_fast();
            for provider in [router.fork(), router.fork_for_new_session()] {
                assert_eq!(
                    provider.credential_mode(),
                    CredentialMode::ApiKey,
                    "{model} {hint:?}"
                );
                assert_eq!(provider.oauth_account_label(), None);
                assert_eq!(provider.model(), router.model());
            }
            assert_eq!(router.credential_mode(), CredentialMode::ApiKey);
            assert_eq!(crate::auth::account_pool::AccountPool::load(), pool);
            let after = crate::config::Config::load().provider;
            assert_eq!(after.default_model, before.default_model);
            assert_eq!(after.default_provider, before.default_provider);
        });
    }
}

#[test]
fn startup_pool_named_defaults_are_preserved_but_unused_profiles_do_not_shadow_native() {
    for (name, kind, model, hint) in [
        ("gateway", "openai-compatible", "gateway:gpt-5.5", None),
        ("openai", "openai-compatible", "gpt-5.5", Some("openai")),
        (
            "gateway",
            "anthropic-compatible",
            "gateway:claude-opus-4-6",
            None,
        ),
        (
            "claude",
            "anthropic-compatible",
            "claude-opus-4-6",
            Some("claude"),
        ),
        ("openai", "openai-compatible", "gpt-5.5", None),
    ] {
        with_clean_provider_test_env(|| {
            let runtime = enter_test_runtime();
            let _guard = runtime.enter();
            let pool = startup_pool_fixture();
            let path = std::path::PathBuf::from(jcode_env::var_os("JCODE_HOME").unwrap())
                .join("config.toml");
            std::fs::write(
                &path,
                format!(
                    r#"
[providers.{name}]
type = "{kind}"
base_url = "https://gateway.example.com/v1"
auth = "none"
[[providers.{name}.models]]
id = "gpt-5.5"
[[providers.{name}.models]]
id = "claude-opus-4-6"
"#
                ),
            )
            .unwrap();
            crate::config::invalidate_config_cache();
            crate::config::Config::set_default_model(Some(model), hint).unwrap();
            // Restore pool order after saving a deliberate default.
            pool.save().unwrap();
            let router = MultiProvider::new_fast();
            let native = name == "openai" && hint.is_none();
            for provider in [router.fork(), router.fork_for_new_session()] {
                assert_eq!(provider.model(), router.model());
                assert_eq!(
                    provider.oauth_account_label().as_deref(),
                    native.then_some("openai-otter"),
                    "{name} {hint:?}"
                );
            }
            if native {
                assert_eq!(router.active_provider(), ActiveProvider::OpenAI);
                assert_eq!(router.credential_mode(), CredentialMode::OAuth);
            } else if kind == "openai-compatible" {
                assert_eq!(
                    ProviderRegistry::new(&router)
                        .active_compatible_profile_id()
                        .as_deref(),
                    Some(name)
                );
            } else {
                assert_eq!(router.active_provider(), ActiveProvider::Claude);
                assert_eq!(
                    jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE").unwrap(),
                    name
                );
            }
            assert_eq!(crate::auth::account_pool::AccountPool::load(), pool);
        });
    }
}

#[test]
fn startup_pool_bare_default_rotates_ready_accounts_without_changing_saved_login() {
    for hint in [None, Some("OpenAI"), Some(" openai "), Some("openai-oauth")] {
        with_clean_provider_test_env(|| {
            let runtime = enter_test_runtime();
            let _guard = runtime.enter();
            let pool = startup_pool_fixture();
            crate::config::Config::set_default_model(Some("gpt-5.5"), hint).unwrap();
            pool.save().unwrap();
            let before = crate::config::Config::load().provider;
            let router = MultiProvider::new_fast();
            assert_eq!(
                router.oauth_account_label().as_deref(),
                Some("openai-otter")
            );
            models::record_provider_unavailable_for_account_label(
                "openai",
                Some("openai-otter"),
                "quota exhausted",
            );
            assert_eq!(
                router
                    .fork_for_new_session()
                    .oauth_account_label()
                    .as_deref(),
                Some("openai-fox")
            );
            models::clear_openai_provider_unavailability_for_account_label(Some("openai-otter"));
            assert_eq!(
                router
                    .fork_for_new_session()
                    .oauth_account_label()
                    .as_deref(),
                Some("openai-otter")
            );
            assert_eq!(
                auth::codex::active_account_label().as_deref(),
                Some("openai-fox")
            );
            assert_eq!(crate::auth::account_pool::AccountPool::load(), pool);
            let after = crate::config::Config::load().provider;
            assert_eq!(after.default_model, before.default_model);
            assert_eq!(after.default_provider, before.default_provider);
        });
    }
}

#[test]
fn startup_pool_excluded_oauth_default_is_not_a_pool_identity() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _guard = runtime.enter();
        let pool = startup_pool_fixture();
        crate::config::Config::set_default_model(
            Some("openai-oauth@openai-panda:gpt-5.5"),
            Some("openai-oauth"),
        )
        .unwrap();
        pool.save().unwrap();
        let router = MultiProvider::new_fast();
        assert_eq!(
            router.oauth_account_label().as_deref(),
            Some("openai-panda")
        );
        assert_eq!(
            router
                .fork_for_new_session()
                .oauth_account_label()
                .as_deref(),
            Some("openai-panda")
        );
    });
}

#[test]
fn startup_pool_claude_default_distinguishes_api_only_auto_from_oauth_alias() {
    for oauth in [false, true] {
        with_clean_provider_test_env(|| {
            let runtime = enter_test_runtime();
            let _guard = runtime.enter();
            let mut pool = startup_pool_fixture();
            crate::env::set_var("ANTHROPIC_API_KEY", "sk-anthropic-test");
            if oauth {
                let label = auth::claude::upsert_account(auth::claude::AnthropicAccount {
                    record_id: None,
                    label: "claude-test".into(),
                    access: "access".into(),
                    refresh: "refresh".into(),
                    expires: chrono::Utc::now().timestamp_millis() + 86_400_000,
                    email: None,
                    subscription_type: Some("max".into()),
                    scopes: vec![],
                })
                .unwrap();
                pool.members.push(format!("claude:{label}"));
                pool.set_priority(&format!("claude:{label}"), 1);
            }
            pool.set_priority("openai:openai-otter", 0);
            crate::config::Config::set_default_model(
                Some("claude-opus-4-6"),
                Some(if oauth { "anthropic-oauth" } else { "claude" }),
            )
            .unwrap();
            pool.save().unwrap();
            let router = MultiProvider::new_fast();
            for provider in [router.fork(), router.fork_for_new_session()] {
                if oauth {
                    assert_eq!(
                        provider.oauth_account_label().as_deref(),
                        Some("openai-otter")
                    );
                } else {
                    assert_eq!(provider.name(), "Claude");
                    assert_eq!(provider.model(), "claude-opus-4-6");
                    assert_eq!(
                        provider.active_resolved_credential(),
                        Some(jcode_provider_core::ResolvedCredential::ApiKey)
                    );
                }
            }
        });
    }
}

#[test]
fn startup_pool_compatible_aliases_rotate_only_enrolled_saved_logins() {
    for hint in [
        "openai-compatible",
        "compat",
        "custom",
        "openai_compatible",
        " Compat ",
    ] {
        for enrolled in [true, false] {
            with_clean_provider_test_env(|| {
                let runtime = enter_test_runtime();
                let _guard = runtime.enter();
                let mut pool = startup_pool_fixture();
                crate::env::set_var("OPENAI_COMPAT_API_KEY", "sk-compatible-test");
                crate::config::Config::set_default_model(Some("gpt-5.5"), Some(hint)).unwrap();
                if enrolled {
                    pool.members.push("openai-compatible".into());
                } else {
                    pool.excluded.push("openai-compatible".into());
                }
                pool.save().unwrap();
                let router = MultiProvider::new_fast();
                assert_eq!(
                    router.oauth_account_label().as_deref(),
                    enrolled.then_some("openai-otter"),
                    "{hint}"
                );
                assert_eq!(
                    router
                        .fork_for_new_session()
                        .oauth_account_label()
                        .as_deref(),
                    enrolled.then_some("openai-otter"),
                    "{hint}"
                );
                if !enrolled {
                    assert_eq!(
                        ProviderRegistry::new(&router)
                            .active_compatible_profile_id()
                            .as_deref(),
                        Some("openai-compatible")
                    );
                }
            });
        }
    }
}

#[test]
fn startup_pool_selects_newest_named_flagship_without_overwriting_explicit_default() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _guard = runtime.enter();
        startup_pool_fixture();
        // Register a fixture that can actually execute the discovered future
        // routes. The shared static-only stub deliberately rejects unknown ids.
        external::register_external_provider(external::OPENAI_RUNTIME, || {
            Arc::new(StubExternalRuntime::new(
                "openai",
                "OpenAI",
                "https",
                &["gpt-6.1-sol", "gpt-6.2-astra", "gpt-99-mini"],
            )) as Arc<dyn Provider>
        });

        for label in ["openai-otter", "openai-fox"] {
            models::populate_account_models_for_scope(
                label,
                vec![
                    "gpt-6.1-sol".into(),
                    "gpt-6.2-astra".into(),
                    "gpt-99-mini".into(),
                ],
            );
        }
        crate::config::Config::set_default_model(None, None).unwrap();
        let router = MultiProvider::new_fast();
        assert_eq!(
            router.oauth_account_label().as_deref(),
            Some("openai-otter")
        );
        assert_eq!(router.model(), "gpt-6.2-astra");
        crate::config::Config::set_default_model(Some("gpt-6.1-sol"), Some("openai")).unwrap();
        let explicit = MultiProvider::new_fast();
        assert_eq!(explicit.model(), "gpt-6.1-sol");
    });
}

#[test]
fn scoped_openai_best_model_prefers_future_named_flagship_but_not_unavailable_routes() {
    with_clean_provider_test_env(|| {
        for (scope, future) in [
            ("named-future-a", "gpt-6.2-astra"),
            ("named-future-b", "gpt-42.7-aurora"),
        ] {
            models::populate_account_models_for_scope(
                scope,
                vec!["gpt-6.1-sol".into(), future.into(), "gpt-99-mini".into()],
            );
            assert_eq!(
                models::get_best_available_openai_model_for_scope(scope).as_deref(),
                Some(future)
            );
            models::record_model_unavailable_for_scope(
                scope,
                future,
                "unsupported for this credential",
            );
            assert_eq!(
                models::get_best_available_openai_model_for_scope(scope).as_deref(),
                Some("gpt-6.1-sol")
            );
        }
    });
}
