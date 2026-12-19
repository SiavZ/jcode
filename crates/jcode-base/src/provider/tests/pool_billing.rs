// Purpose: Exercise automatic quota routing, excluded accounts and explicit metered choices.
// Invariants: Pin subscription failures before considering API spending and preserve session-scoped account selections.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn auto_subscription_failure_is_pinned_before_any_api_spending() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
            let mut pool = crate::auth::account_pool::AccountPool::load();
            pool.excluded.push("openai-api".into());
            pool.save().unwrap();
            let original = Arc::new(BoundAccountRoutingProvider {
                attempts: attempts.clone(),
                failures: [("openai-otter".into(), "401 OAuth refresh rejected".into())].into(),
                label: Mutex::new("unbound".into()),
                mode: Mutex::new(CredentialMode::Auto),
            });
            *provider.openai.write().unwrap() = Some(original.clone());
            let global_before = auth::codex::active_account_label();
            let error = provider
                .complete(&[], &[], "system", None)
                .await
                .err()
                .unwrap();
            let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
            assert_eq!(
                prompt.target_route.as_deref(),
                Some("openai-oauth@openai-fox:gpt-5.4")
            );
            assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
            assert_eq!(
                provider.oauth_account_label().as_deref(),
                Some("openai-otter")
            );
            assert_eq!(
                provider.openai_provider().unwrap().credential_mode(),
                CredentialMode::OAuth
            );
            assert_eq!(original.credential_mode(), CredentialMode::Auto);
            assert_eq!(original.oauth_account_label().as_deref(), Some("unbound"));
            assert_eq!(auth::codex::active_account_label(), global_before);
        });
    });
}

#[test]
fn auto_initial_account_skips_known_quota_before_sending_in_both_modes() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            for split in [false, true] {
                let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                bind_fixture_account(&provider, &attempts, "unbound", &[]);
                provider.openai_provider().unwrap().set_credential_mode(CredentialMode::Auto).unwrap();
                let _quota_cleanup = crate::usage::RemoteUsageTestGuard::new();
                crate::usage::set_remote_account_usage(vec![], vec![
                    exhausted_account_snapshot("openai-otter"),
                    exhausted_account_snapshot("openai-fox"),
                ]);
                assert!(models::provider_unavailability_detail_for_account_label(
                    "openai", Some("openai-otter")
                ).is_none(), "quota is known without a prior request failure");
                let original = provider.openai_provider().unwrap();
                let result = if split {
                    provider.complete_split(&[], &[], "static", "dynamic", None).await
                } else {
                    provider.complete(&[], &[], "system", None).await
                };
                assert!(result.is_ok(), "initial Auto must choose the ready pool member, not prompt after binding the exhausted one");
                assert_eq!(*attempts.lock().unwrap(), ["openai-panda"]);
                assert_eq!(provider.oauth_account_label().as_deref(), Some("openai-panda"));
                assert_eq!(provider.credential_mode(), CredentialMode::OAuth);
                assert_eq!(original.credential_mode(), CredentialMode::Auto);
                assert_eq!(auth::codex::active_account_label().as_deref(), Some("openai-otter"));
            }
        });
    });
}

#[test]
fn auto_initial_anthropic_account_skips_weekly_quota_without_cooldown() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _guard = runtime.enter();
        let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
        for label in ["claude-otter", "claude-fox", "claude-panda"] {
            auth::claude::upsert_account(auth::claude::AnthropicAccount {
                record_id: None,
                label: label.into(),
                access: "access".into(),
                refresh: "refresh".into(),
                expires: chrono::Utc::now().timestamp_millis() + 86_400_000,
                email: None,
                subscription_type: Some("max".into()),
                scopes: vec![],
            })
            .unwrap();
            models::clear_claude_provider_unavailability_for_account_label(Some(label));
        }
        auth::claude::set_active_account_override(Some("claude-otter".into()));
        let pool = crate::auth::account_pool::AccountPool {
            members: vec!["claude:claude-otter".into(), "claude:claude-fox".into()],
            excluded: vec!["claude:claude-panda".into()],
            ..Default::default()
        };
        pool.save().unwrap();
        let original = Arc::new(BoundAccountRoutingProvider {
            attempts,
            failures: HashMap::new(),
            label: Mutex::new("unbound".into()),
            mode: Mutex::new(CredentialMode::Auto),
        });
        *provider.anthropic.write().unwrap() = Some(original.clone());
        let _quota_cleanup = crate::usage::RemoteUsageTestGuard::new();
        crate::usage::set_remote_account_usage(
            vec![
                serde_json::from_value(serde_json::json!({
                    "label": "claude-otter", "exhausted": false,
                    "five_hour_ratio": 0.1, "seven_day_ratio": 1.0,
                    "resets_at": "2999-01-01T00:00:00Z"
                }))
                .unwrap(),
            ],
            vec![],
        );
        provider
            .bind_auto_account_for_request(ActiveProvider::Claude)
            .unwrap();
        assert_eq!(
            provider
                .selected_account_for_provider(ActiveProvider::Claude)
                .as_deref(),
            Some("claude-fox")
        );
        assert_eq!(
            auth::claude::active_account_label().as_deref(),
            Some("claude-otter")
        );
        assert_eq!(original.credential_mode(), CredentialMode::Auto);
        assert_eq!(crate::auth::account_pool::AccountPool::load(), pool);
    });
}

#[test]
fn auto_initial_quota_routing_preserves_pins_disabled_failover_and_pool_boundaries() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _guard = runtime.enter();
        for case in ["pinned", "api", "disabled", "no-ready", "excluded-targets"] {
            crate::env::set_var(
                "JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
                if case == "disabled" { "false" } else { "true" },
            );
            let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
            bind_fixture_account(&provider, &attempts, "openai-otter", &[]);
            let original = provider.openai_provider().unwrap();
            original
                .set_credential_mode(match case {
                    "pinned" => CredentialMode::OAuth,
                    "api" => CredentialMode::ApiKey,
                    _ => CredentialMode::Auto,
                })
                .unwrap();
            let _quota_cleanup = crate::usage::RemoteUsageTestGuard::new();
            let mut snapshots = vec![exhausted_account_snapshot("openai-otter")];
            if case == "no-ready" {
                snapshots.extend([
                    exhausted_account_snapshot("openai-fox"),
                    exhausted_account_snapshot("openai-panda"),
                ]);
            }
            crate::usage::set_remote_account_usage(vec![], snapshots);
            let mut pool = crate::auth::account_pool::AccountPool::load();
            pool.excluded.push("openai-api".into());
            if case == "excluded-targets" {
                pool.members.retain(|member| {
                    !matches!(member.as_str(), "openai:openai-fox" | "openai:openai-panda")
                });
                pool.excluded
                    .extend(["openai:openai-fox".into(), "openai:openai-panda".into()]);
            }
            pool.save().unwrap();
            provider
                .bind_auto_account_for_request(ActiveProvider::OpenAI)
                .unwrap();
            assert_eq!(
                provider
                    .openai_provider()
                    .unwrap()
                    .oauth_account_label()
                    .as_deref(),
                Some("openai-otter"),
                "{case}"
            );
            assert_eq!(
                provider.openai_provider().unwrap().credential_mode(),
                match case {
                    "api" => CredentialMode::ApiKey,
                    _ => CredentialMode::OAuth,
                },
                "{case}"
            );
            assert!(attempts.lock().unwrap().is_empty());
            assert_eq!(
                auth::codex::active_account_label().as_deref(),
                Some("openai-otter")
            );
            assert_eq!(crate::auth::account_pool::AccountPool::load(), pool);
        }
    });
}

#[test]
fn pinned_account_prompts_use_session_identity_and_apply_without_global_override() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            use futures::StreamExt;
            for split in [false, true] {
                let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                bind_fixture_account(
                    &provider,
                    &attempts,
                    "openai-fox",
                    &[("openai-fox", "429 quota exhausted")],
                );
                let sibling = provider.fork();
                let result = if split {
                    provider
                        .complete_split(&[], &[], "static", "dynamic", None)
                        .await
                } else {
                    provider.complete(&[], &[], "system", None).await
                };
                let error = result.err().unwrap();
                let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
                let route = prompt.target_route.unwrap();
                assert_eq!(route, "openai-oauth@openai-otter:gpt-5.4");
                assert_eq!(*attempts.lock().unwrap(), ["openai-fox"]);
                assert_eq!(
                    provider.oauth_account_label().as_deref(),
                    Some("openai-fox")
                );
                assert_eq!(sibling.oauth_account_label().as_deref(), Some("openai-fox"));
                assert!(
                    crate::provider::models::provider_unavailability_detail_for_account_label(
                        "openai",
                        Some("openai-fox")
                    )
                    .is_some()
                );
                assert!(
                    crate::provider::models::provider_unavailability_detail_for_account_label(
                        "openai",
                        Some("openai-otter")
                    )
                    .is_none()
                );
                assert!(MultiProvider::is_failover_route_pool_approved(&route));
                provider.set_model(&route).unwrap();
                let mut stream = provider.complete(&[], &[], "system", None).await.unwrap();
                assert!(stream.next().await.unwrap().is_ok());
                assert_eq!(*attempts.lock().unwrap(), ["openai-fox", "openai-otter"]);
                assert_eq!(
                    provider.oauth_account_label().as_deref(),
                    Some("openai-otter")
                );
                assert_eq!(sibling.oauth_account_label().as_deref(), Some("openai-fox"));
                assert_eq!(
                    auth::codex::active_account_label().as_deref(),
                    Some("openai-otter")
                );
            }
        });
    });
}

#[test]
fn pool_order_can_choose_explicit_api_before_same_vendor_oauth() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
            bind_fixture_account(
                &provider,
                &attempts,
                "openai-otter",
                &[("openai-otter", "429 quota exhausted")],
            );
            let mut pool = crate::auth::account_pool::AccountPool::load();
            pool.members.insert(1, "openai-api".into());
            // Explicit priority may opt a metered identity ahead of subscriptions.
            pool.set_priority("openai-api", 0);
            pool.save().unwrap();
            let error = provider
                .complete(&[], &[], "system", None)
                .await
                .err()
                .unwrap();
            let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
            let route = prompt.target_route.unwrap();
            assert!(
                route.starts_with("openai-api:"),
                "exact metered identity should follow configured order: {route}"
            );
            assert!(MultiProvider::is_failover_route_pool_approved(&route));
            assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
            pool.members.retain(|key| key != "openai-api");
            pool.excluded.push("openai-api".into());
            pool.save().unwrap();
            assert!(!MultiProvider::is_failover_route_pool_approved(&route));
            let error = provider
                .complete(&[], &[], "system", None)
                .await
                .err()
                .unwrap();
            let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
            assert_eq!(
                prompt.target_route.as_deref(),
                Some("openai-oauth@openai-fox:gpt-5.4")
            );
            assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
        });
    });
}
