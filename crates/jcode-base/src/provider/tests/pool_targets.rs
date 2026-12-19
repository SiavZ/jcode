// Purpose: Check bound request failover and target eligibility at prompt and countdown time.
// Invariants: Reject missing, expired, undersized, excluded or cooled targets before sending an alternate request.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn pinned_complete_can_cross_pool_boundary_for_context_or_disabled_same_provider() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            crate::env::set_var("ANTHROPIC_API_KEY", "sk-test-cross-pool");
            // With same-provider failover on, the per-window account engine
            // owns the request (the agent compacts on context limits), so the
            // cross-pool prompt is exercised with it off.
            for (same_provider_enabled, failure) in [(false, "429 quota exhausted")] {
                crate::env::set_var(
                    "JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
                    if same_provider_enabled {
                        "true"
                    } else {
                        "false"
                    },
                );
                for split in [false, true] {
                    let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                    bind_fixture_account(
                        &provider,
                        &attempts,
                        "openai-otter",
                        &[("openai-otter", failure)],
                    );
                    let mut pool = crate::auth::account_pool::AccountPool::load();
                    pool.members.insert(1, "anthropic-api".into());
                    pool.save().unwrap();
                    let result = if split {
                        provider
                            .complete_split(&[], &[], "static", "dynamic", None)
                            .await
                    } else {
                        provider.complete(&[], &[], "system", None).await
                    };
                    let error = result.err().expect("pre-switch cross-provider prompt");
                    let prompt = parse_failover_prompt_message(&error.to_string())
                        .expect("typed exact route prompt");
                    assert_eq!(prompt.to_provider, "claude");
                    let route = prompt.target_route.expect("exact API route");
                    assert!(route.starts_with("claude-api:"), "{route}");
                    assert!(MultiProvider::is_failover_route_pool_approved(&route));
                    assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
                    assert_eq!(
                        provider.oauth_account_label().as_deref(),
                        Some("openai-otter")
                    );
                    assert_eq!(
                        auth::codex::active_account_label().as_deref(),
                        Some("openai-otter")
                    );
                    assert_eq!(
                        crate::provider::models::provider_unavailability_detail_for_account_label(
                            "openai",
                            Some("openai-otter")
                        )
                        .is_some(),
                        !same_provider_enabled,
                        "context-only failure must not poison account cooldown"
                    );
                    if same_provider_enabled {
                        let model = route.split_once(':').unwrap().1;
                        assert!(
                            crate::provider::models::context_limit_for_model_with_provider(
                                model,
                                Some("claude")
                            )
                            .unwrap()
                                > 1024
                        );
                    }
                }
            }
        });
    });
}

#[test]
fn exact_target_readiness_rejects_dead_refresh_and_unavailable_model() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let (_provider, _attempts, _cleanup) = account_routing_fixture(&[]);
        let route = "openai-oauth@openai-fox:gpt-5.4";
        auth::codex::upsert_account_from_tokens("openai-fox", "expired", "", None, Some(1))
            .unwrap();
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        auth::codex::upsert_account_from_tokens(
            "openai-fox",
            "expired",
            "dead-refresh-fox",
            None,
            Some(1),
        )
        .unwrap();
        crate::auth::refresh_state::record_permanent_rejection(
            "openai",
            "dead-refresh-fox",
            "invalid_grant",
        )
        .unwrap();
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        auth::codex::upsert_account_from_tokens(
            "openai-fox",
            "fresh",
            "new-refresh-fox",
            None,
            None,
        )
        .unwrap();
        assert!(MultiProvider::is_failover_route_pool_approved(route));
        crate::provider::models::record_model_unavailable_for_scope(
            "openai-fox",
            "gpt-5.4",
            "model access denied",
        );
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        crate::provider::models::clear_model_unavailable_for_scope("openai-fox", "gpt-5.4");
        assert!(!MultiProvider::is_failover_route_pool_approved(
            "openai-oauth@openai-fox:not-a-model"
        ));
    });
}

#[test]
fn context_failover_never_offers_known_too_small_routes() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let (provider, _attempts, _cleanup) = account_routing_fixture(&[]);
        assert!(
            provider
                .cross_provider_pool_prompt(
                    ActiveProvider::OpenAI,
                    ActiveProvider::Claude,
                    "context length exceeded".into(),
                    0,
                    usize::MAX
                )
                .is_none()
        );
    });
}

#[test]
fn missing_or_excluded_pins_never_fallback() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            for label in ["missing", "openai-wolf"] {
                let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                bind_fixture_account(
                    &provider,
                    &attempts,
                    label,
                    &[(label, "429 quota exhausted")],
                );
                let error = provider
                    .complete(&[], &[], "system", None)
                    .await
                    .err()
                    .unwrap();
                assert!(parse_failover_prompt_message(&error.to_string()).is_none());
                assert_eq!(
                    attempts.lock().unwrap().len(),
                    usize::from(label != "missing")
                );
                assert_eq!(provider.oauth_account_label().as_deref(), Some(label));
                assert_eq!(
                    auth::codex::active_account_label().as_deref(),
                    Some("openai-otter")
                );
            }
        });
    });
}

#[test]
fn timer_target_revalidation_rejects_deleted_excluded_and_cooled_accounts() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let (_provider, _attempts, _cleanup) = account_routing_fixture(&[]);
        let route = "openai-oauth@openai-fox:gpt-5.4";
        assert!(MultiProvider::is_failover_route_pool_approved(route));
        let mut pool = crate::auth::account_pool::AccountPool::load();
        pool.members.retain(|member| member != "openai:openai-fox");
        pool.excluded.push("openai:openai-fox".into());
        pool.save().unwrap();
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        pool.excluded.retain(|member| member != "openai:openai-fox");
        pool.save().unwrap();
        crate::provider::models::record_provider_unavailable_for_account_label(
            "openai",
            Some("openai-fox"),
            "429 quota exhausted",
        );
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        crate::provider::models::clear_openai_provider_unavailability_for_account_label(Some(
            "openai-fox",
        ));
        auth::codex::remove_account("openai-fox").unwrap();
        assert!(!MultiProvider::is_failover_route_pool_approved(route));
        assert!(!MultiProvider::is_failover_route_pool_approved(
            "openai-oauth:gpt-5.4"
        ));
        assert!(!MultiProvider::is_failover_route_pool_approved(
            "openai-api:gpt-5.4"
        ));
    });
}

#[test]
fn account_router_prompts_before_any_alternate_request_in_both_completion_modes() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            for split in [false, true] {
                let (provider, attempts, _cleanup) =
                    account_routing_fixture(&[("openai-otter", "429 Too Many Requests")]);
                let runtime = provider.openai_provider().unwrap();
                let result = if split {
                    provider
                        .complete_split(&[], &[], "static", "dynamic", None)
                        .await
                } else {
                    provider.complete(&[], &[], "system", None).await
                };
                let error = result.err().expect("return pre-switch prompt");
                let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
                assert_eq!(
                    prompt.target_route.as_deref(),
                    Some("openai-oauth@openai-fox:gpt-5.4")
                );
                assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
                assert_eq!(
                    auth::codex::active_account_label().as_deref(),
                    Some("openai-otter")
                );
                assert!(Arc::ptr_eq(&runtime, &provider.openai_provider().unwrap()));
                assert!(
                    crate::provider::models::provider_unavailability_detail_for_account_label(
                        "openai",
                        Some("openai-otter")
                    )
                    .is_some()
                );
                assert!(
                    crate::provider::models::provider_unavailability_detail_for_account_label(
                        "openai",
                        Some("openai-fox")
                    )
                    .is_none()
                );
            }
        });
    });
}

#[test]
fn account_router_cached_failure_skips_spent_and_excluded_accounts_without_requests() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
            crate::provider::models::record_provider_unavailable_for_account_label(
                "openai",
                Some("openai-otter"),
                "quota exhausted",
            );
            crate::provider::models::record_provider_unavailable_for_account_label(
                "openai",
                Some("openai-fox"),
                "quota exhausted",
            );
            let error = provider
                .complete(&[], &[], "system", None)
                .await
                .err()
                .unwrap();
            let prompt = parse_failover_prompt_message(&error.to_string()).unwrap();
            assert_eq!(
                prompt.target_route.as_deref(),
                Some("openai-oauth@openai-panda:gpt-5.4")
            );
            assert!(attempts.lock().unwrap().is_empty());
            assert!(!MultiProvider::is_failover_route_pool_approved(
                "openai-oauth@openai-wolf:gpt-5.4"
            ));
            assert!(!MultiProvider::is_failover_route_pool_approved(
                "openai-oauth@openai-fox:gpt-5.4"
            ));
        });
    });
}
