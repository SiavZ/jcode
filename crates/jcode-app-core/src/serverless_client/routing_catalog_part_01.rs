// Purpose: Preserve the routing catalog implementation in bounded source parts.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_uses_only_ready_same_model_oauth_siblings_at_bootstrap() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let keys = ["openai:busy", "openai-api", "openai:wrong", "openai:ready"].map(str::to_owned);
        let models = |k: &str| {
            vec![
                if k == "openai:wrong" {
                    "gpt-other"
                } else {
                    "gpt-future"
                }
                .to_owned(),
            ]
        };
        let catalog = |keys: &[String]| build_with_health(keys, models, |k| k != "openai:busy");
        let mut selected = initial_selection_with("openai", &keys, |keys| build(keys, models));
        let mut pinned = selected.clone();
        pinned.allow_account_failover = false;
        prefer_ready_sibling(&mut pinned, &keys, catalog);
        assert_eq!(pinned.account_label().as_deref(), Some("busy"));
        prefer_ready_sibling(&mut selected, &keys[..3], catalog);
        assert_eq!(selected.account_label().as_deref(), Some("busy"));
        let mut pool = crate::auth::account_pool::AccountPool::default();
        pool.excluded.push("openai:ready".into());
        pool.save().unwrap();
        prefer_ready_sibling(&mut selected, &keys, catalog);
        assert_eq!(selected.account_label().as_deref(), Some("busy"));
        pool.excluded.clear();
        pool.save().unwrap();
        prefer_ready_sibling(&mut selected, &keys, catalog);
        assert_eq!(selected.account_label().as_deref(), Some("ready"));
        assert_eq!(selected.route.unwrap().model, "gpt-future");
    }

    #[test]
    fn default_session_pins_uploaded_primary_account_and_actual_model() {
        let keys = [
            "claude:uploaded",
            "claude:other",
            "anthropic-api",
            "openai:work",
        ]
        .map(str::to_owned);
        let selected = initial_selection_with("anthropic", &keys, |keys| {
            assert_eq!(keys, &["claude:uploaded"]);
            build(keys, |_| vec!["claude-future-2099".into()])
        });
        assert_eq!(selected.account_label().as_deref(), Some("uploaded"));
        assert!(selected.allow_account_failover);
        let manual = selected
            .select(
                "claude-oauth@uploaded:claude-future-2099",
                "https://runtime.jcode.sh",
            )
            .unwrap();
        assert!(!manual.allow_account_failover);
        assert_eq!(manual.account_label(), selected.account_label());
        assert_eq!(selected.route.unwrap().model, "claude-future-2099");
        let selected = initial_selection_with("openai", &keys, |keys| {
            assert_eq!(keys, &["openai:work"]);
            build(keys, |_| vec!["gpt-future-2099".into()])
        });
        assert_eq!(selected.account_label().as_deref(), Some("work"));
        assert_eq!(
            selected.route.unwrap().api_method.as_deref(),
            Some("openai-oauth@work")
        );
    }

    #[test]
    fn configured_default_model_wins_over_grant_provider_default() {
        let keys = ["claude:otter", "openai:otter"].map(str::to_owned);
        let selected = configured_default_selection(Some("gpt-future-2099"), &keys, |keys| {
            let gpt = keys[0].starts_with("openai");
            build(keys, move |_| {
                vec![
                    if gpt {
                        "gpt-future-2099"
                    } else {
                        "claude-future-2099"
                    }
                    .into(),
                ]
            })
        })
        .expect("configured model is routable");
        assert_eq!(selected.provider, "openai");
        assert_eq!(
            selected.route.unwrap().api_method.as_deref(),
            Some("openai-oauth@otter")
        );
        assert!(
            configured_default_selection(Some("missing"), &keys, |keys| build(keys, |_| vec![
                "gpt-future-2099".into()
            ]))
            .is_none()
        );
    }

    #[test]
    fn configured_oauth_method_pins_the_model_not_the_default_account() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        for (family, model) in [("openai", "gpt-6.3-astra"), ("claude", "claude-opus-5-5")] {
            let keys = [
                "other:unrelated".to_owned(),
                format!("{family}:spent"),
                format!("{family}:healthy"),
                "openai-api".to_owned(),
                "anthropic-api".to_owned(),
            ];
            let models = |_: &str| vec![model.to_owned()];
            let select = |spec: &str| {
                configured_default_selection(Some(spec), &keys, |keys| build(keys, models)).unwrap()
            };
            let catalog =
                |keys: &[String]| build_with_health(keys, models, |k| !k.ends_with(":spent"));
            // default_provider = "openai-oauth" plus a bare default_model
            // takes the same path as a credential-qualified default_model.
            let mut selected = select(&format!("{family}-oauth:{model}"));
            assert_eq!(selected.account_label().as_deref(), Some("spent"));
            assert!(selected.allow_account_failover && !selected.allow_model_fallback);
            prefer_ready_sibling(&mut selected, &keys, catalog);
            assert_eq!(selected.account_label().as_deref(), Some("healthy"));
            assert_eq!(selected.route.unwrap().model, model);

            let mut pinned = select(&format!("{family}-oauth@spent:{model}"));
            prefer_ready_sibling(&mut pinned, &keys, catalog);
            assert_eq!(pinned.account_label().as_deref(), Some("spent"));
            assert!(!pinned.allow_account_failover && !pinned.allow_model_fallback);
        }
    }

    #[test]
    fn restored_implicit_login_uses_the_uploaded_primary_and_honors_late_model_denials() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let model = "gpt-future-routing-2099";
        let labels = ["router-a", "router-b", "router-c"];
        let keys = labels.map(|label| format!("openai:{label}"));
        let _keys =
            jcode_env::EnvVarGuard::set(super::super::SERVERLESS_VAULT_KEYS_ENV, keys.join(","));
        for label in labels {
            provider::populate_account_models_for_scope(label, vec![model.to_owned()]);
        }
        let relay = super::super::exact_route::Selection::new("openai".into());
        let mut selected = relay
            .select(&format!("openai-oauth:{model}"), "http://127.0.0.1:1")
            .unwrap();
        assert_eq!(selected.account_label().as_deref(), Some("router-a"));
        assert!(selected.allow_account_failover && !selected.allow_model_fallback);
        assert!(!restrict_model_denials(&mut selected, &keys));
        let mut pinned = relay
            .select(
                &format!("openai-oauth@router-a:{model}"),
                "http://127.0.0.1:1",
            )
            .unwrap();
        for label in &labels[..2] {
            provider::models::record_model_unavailable_for_scope(
                label,
                model,
                "not available for your account",
            );
        }
        assert!(restrict_model_denials(&mut selected, &keys));
        assert_eq!(selected.account_label().as_deref(), Some("router-c"));
        assert_eq!(selected.route.as_ref().unwrap().model, model);
        assert!(selected.allow_account_failover);
        assert!(!restrict_model_denials(&mut pinned, &keys));
        assert_eq!(pinned.account_label().as_deref(), Some("router-a"));
        for label in &labels[..2] {
            provider::models::clear_model_unavailable_for_scope(label, model);
        }
        assert!(!restrict_model_denials(&mut selected, &keys));
    }

    #[test]
    fn configured_oauth_default_never_guesses_a_login_or_substitutes_an_api_key() {
        for keys in [
            vec!["openai-api", "claude:other"],
            vec!["openai", "openai:other"],
            vec!["openai:bad@label", "openai:other"],
        ] {
            let keys: Vec<_> = keys.into_iter().map(str::to_owned).collect();
            let selected = configured_default_selection(
                Some("openai-oauth:gpt-6.3-astra"),
                &keys,
                |_| unreachable!(),
            )
            .unwrap();
            assert!(!selected.allow_account_failover);
            assert_eq!(
                selected.route.unwrap().api_method.as_deref(),
                Some("openai-oauth")
            );
        }
    }

    #[test]
    fn configured_models_keep_their_billing_route_and_pin() {
        for (oauth, api, model) in [
            ("openai", "openai-api", "gpt-6.1-sol"),
            ("claude", "anthropic-api", "claude-opus-5-5"),
        ] {
            for keys in [[oauth, api], [api, oauth]] {
                let keys = keys.map(str::to_owned);
                let select = |spec: &str| {
                    configured_default_selection(Some(spec), &keys, |keys| {
                        build(keys, |key| {
                            if key == api {
                                vec![model.to_owned()]
                            } else {
                                vec![]
                            }
                        })
                    })
                    .unwrap()
                };
                let bare = select(model);
                assert_eq!(
                    bare.explicit_credential(),
                    Some(jcode_provider_core::ResolvedCredential::Oauth)
                );
                assert!(!bare.allow_account_failover && !bare.allow_model_fallback);
                let named = select(&format!("{oauth}-oauth@work:{model}"));
                assert_eq!(named.account_label().as_deref(), Some("work"));
                assert!(!named.allow_account_failover && !named.allow_model_fallback);
                let metered = select(&format!("{api}:{model}"));
                assert_eq!(
                    metered.explicit_credential(),
                    Some(jcode_provider_core::ResolvedCredential::ApiKey)
                );
                assert!(!metered.allow_account_failover && !metered.allow_model_fallback);
            }
        }
    }

    #[tokio::test]
    async fn first_prompt_uses_only_the_automatic_logins_latest_catalog() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let keys = ["openai:cold-login", "openai:another-login", "openai-api"].map(str::to_owned);
        let default = jcode_provider_core::DEFAULT_OPENAI_MODEL;
        let mut selected = initial_selection_with("openai", &keys, |keys| {
            build(keys, |_| vec![default.into()])
        });
        let mut manual = selected.select_spec(default).unwrap();
        assert!(manual.allow_account_failover && !manual.allow_model_fallback);
        provider::populate_account_models_for_scope("another-login", vec![default.into()]);
        provider::populate_account_models_for_scope(
            "cold-login",
            vec!["codex-auto-review".into(), "gpt-6-luna".into()],
        );
        reconcile_openai_default(&mut selected, true).await;
        reconcile_openai_default(&mut manual, true).await;
        assert_eq!(selected.account_label(), manual.account_label());
        assert_eq!(selected.account_label().as_deref(), Some("cold-login"));
        assert_eq!(manual.route.unwrap().model, default);
        assert_eq!(selected.route.unwrap().model, "gpt-6-luna");
    }

    #[test]
    fn default_session_never_guesses_a_different_login_or_credential() {
        let keys = ["claude", "claude:other", "anthropic-api"].map(str::to_owned);
        assert!(
            initial_selection_with("anthropic", &keys, |_| panic!(
                "unidentified primary must stay unbound"
            ))
            .route
            .is_none()
        );
        let keys = ["claude:primary", "claude:other"].map(str::to_owned);
        assert!(
            initial_selection_with("anthropic", &keys, |_| Vec::new())
                .route
                .is_none()
        );
        let keys = ["openai-api"].map(str::to_owned);
        let selected = initial_selection_with("openai", &keys, |keys| {
            build(keys, |_| vec!["gpt-future-2099".into()])
        });
        assert_eq!(
            selected.explicit_credential(),
            Some(jcode_provider_core::ResolvedCredential::ApiKey)
        );
        assert_eq!(selected.account_label(), None);
    }

    #[test]
    fn cached_future_models_are_discovered_without_cross_account_leakage() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        provider::populate_anthropic_models_for_scope(
            "oauth::router-test-otter",
            vec!["claude-future-2099".into()],
        );
        provider::populate_anthropic_models_for_scope(
            "oauth::router-test-work",
            vec!["claude-work-2100".into()],
        );
        provider::populate_account_models_for_scope(
            "router-test-personal",
            vec!["gpt-future-2099".into()],
        );
        let keys = [
            "claude:router-test-otter",
            "claude:router-test-work",
            "openai:router-test-personal",
        ]
        .map(str::to_owned);
        let routes = routes(&keys);
        assert!(
            routes
                .iter()
                .any(|route| route.model == "claude-future-2099"
                    && route.api_method == "claude-oauth@router-test-otter")
        );
        assert!(routes.iter().any(|route| route.model == "gpt-future-2099"
            && route.api_method == "openai-oauth@router-test-personal"));
        assert!(
            !routes
                .iter()
                .any(|route| route.model == "claude-future-2099"
                    && route.api_method == "claude-oauth@router-test-work")
        );
    }

    #[test]
    fn exhausted_uploaded_accounts_are_visible_but_not_fallback_candidates() {
        let keys = ["claude:empty", "claude:ready"].map(str::to_owned);
        let routes = build_with_health(
            &keys,
            |_| vec!["claude-future".into()],
            |key| key == "claude:ready",
        );
        assert_eq!(routes.len(), 2);
        assert!(!routes[0].available);
        assert!(routes[1].available);
    }

    #[test]
    fn future_models_keep_each_saved_account_and_api_identity() {
        let keys = [
            "claude:otter",
            "claude:work",
            "anthropic-api",
            "claude:otter",
        ]
        .map(str::to_owned);
        let routes = build(&keys, |_| vec!["claude-future-2099".into()]);
        assert_eq!(routes.len(), 3);
        assert_eq!(routes[0].api_method, "claude-oauth@otter");
        assert_eq!(routes[1].api_method, "claude-oauth@work");
        assert_eq!(routes[2].api_method, "anthropic-api-key");
        for route in routes {
            assert_eq!(route.model, "claude-future-2099");
            let selected = super::super::exact_route::Selection::new("openai".into())
                .select(
                    &format!("{}:{}", route.api_method, route.model),
                    "https://runtime.jcode.sh",
                )
                .unwrap();
            assert_eq!(
                selected.route.unwrap().api_method.as_deref(),
                Some(route.api_method.as_str())
            );
        }
    }

    #[test]
    fn missing_catalog_does_not_turn_provider_into_a_model() {
        assert!(build(&["unknown".into()], |_| vec![]).is_empty());
    }

    #[test]
    fn oauth_does_not_advertise_platform_only_models() {
        let routes = build(&["openai:a".into(), "openai-api".into()], |_| {
            vec!["gpt-5.4-pro".into()]
        });
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].api_method, "openai-api-key");
    }

    #[test]
    fn cached_catalog_discovers_arbitrary_model_for_named_account() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        provider::populate_anthropic_models_for_scope(
            "oauth::routing-catalog-test",
            vec!["claude-future-2099".into()],
        );
        let routes = routes(&["claude:routing-catalog-test".into()]);
        assert!(
            routes
                .iter()
                .any(|route| route.model == "claude-future-2099"
                    && route.api_method == "claude-oauth@routing-catalog-test")
        );
        assert!(!routes.iter().any(|route| route.model == "anthropic"));
    }

    #[test]
    fn distinct_openai_account_catalogs_do_not_leak_models() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        provider::populate_account_models_for_scope(
            "routing-personal",
            vec!["gpt-future-personal-2099".into()],
        );
        provider::populate_account_models_for_scope(
            "routing-work",
            vec!["gpt-future-work-2099".into()],
        );
        let routes = routes(&[
            "openai:routing-personal".into(),
            "openai:routing-work".into(),
        ]);
        assert!(
            routes
                .iter()
                .any(|route| route.model == "gpt-future-personal-2099"
                    && route.api_method == "openai-oauth@routing-personal")
        );
        assert!(
            routes
                .iter()
                .any(|route| route.model == "gpt-future-work-2099"
                    && route.api_method == "openai-oauth@routing-work")
        );
        assert!(
            !routes
                .iter()
                .any(|route| route.model == "gpt-future-personal-2099"
                    && route.api_method == "openai-oauth@routing-work")
        );
    }

    #[tokio::test]
    async fn forced_refresh_bypasses_fresh_cache_and_keeps_last_good_on_failure() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let scope = "oauth::routing-refresh-no-credential";
        let key = "claude:routing-refresh-no-credential";
        provider::populate_anthropic_models_for_scope(scope, vec!["claude-future-2099".into()]);
        assert!(!provider::should_refresh_anthropic_model_catalog_for_scope(
            scope
        ));
        // A fresh prefetch does not need credentials or a network request.
        refresh_key(key, false).await.unwrap();
        // Force must attempt discovery even when fresh, so missing credentials
        // return an error instead of falsely claiming a successful refresh.
        assert!(refresh_key(key, true).await.is_err());
        assert!(models_for_key(key).contains(&"claude-future-2099".into()));

        let scope = "routing-refresh-openai-no-credential";
        let key = "openai:routing-refresh-openai-no-credential";
        provider::populate_account_models_for_scope(scope, vec!["gpt-future-2099".into()]);
        refresh_key(key, false).await.unwrap();
        assert!(refresh_key(key, true).await.is_err());
        assert!(models_for_key(key).contains(&"gpt-future-2099".into()));
    }
}
