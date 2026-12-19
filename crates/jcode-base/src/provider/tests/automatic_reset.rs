// Purpose: Exercise reset routing for live and cached account failures.
// Invariants: Prefer ready eligible routes before redemption while preserving same-provider rotation and cooldown policy.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// └── crates/jcode-provider-core/src/lib.rs
use super::*;

#[test]
fn automatic_reset_request_routes_first_for_live_and_cached_failures() {
    for cached in [false, true] {
        for split in [false, true] {
            with_clean_provider_test_env(|| {
                enter_test_runtime().block_on(async {
                    let mut config = crate::config::Config::load();
                    config.provider.openai_auto_banked_reset = true;
                    config.save().unwrap();
                    let (provider, attempts, _cleanup) =
                        account_routing_fixture(&[("openai-otter", "usage exhausted")]);
                    if cached {
                        models::record_provider_unavailable_for_account_label(
                            "openai",
                            Some("openai-otter"),
                            "usage exhausted",
                        );
                    }
                    let result = if split {
                        provider
                            .complete_split(&[], &[], "static", "dynamic", None)
                            .await
                    } else {
                        provider.complete(&[], &[], "system", None).await
                    };
                    let error = result
                        .err()
                        .expect("alternate route must precede reset spending");
                    let prompt = parse_failover_prompt_message(&error.to_string())
                        .expect("preserve exact structured prompt");
                    assert_eq!(
                        prompt.target_route.as_deref(),
                        Some("openai-oauth@openai-fox:gpt-5.4")
                    );
                    assert!(prompt.reason.starts_with("usage exhausted"));
                    assert!(
                        !prompt.reason.contains("[jcode-provider-failover]"),
                        "do not nest a routing prompt"
                    );
                    assert_eq!(attempts.lock().unwrap().len(), usize::from(!cached));
                    assert_eq!(
                        auth::codex::active_account_label().as_deref(),
                        Some("openai-otter")
                    );
                });
            });
        }
    }
}

#[test]
fn automatic_reset_defers_to_ready_pool_route_before_any_redemption() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let mut config = crate::config::Config::load();
        config.provider.anthropic_auto_fable_reset = true;
        config.save().unwrap();
        let provider = agent_failover_fixture(&["gpt-5.4"]);
        let error = rt
            .block_on(provider.try_auto_banked_reset(
                ActiveProvider::Claude,
                "usage exhausted",
                &[],
                &[],
                CompletionMode::Unified { system: "" },
            ))
            .expect_err("ready alternate must route, not redeem");
        assert!(error.to_string().contains("openai-api:gpt-5.4"));
        assert!(
            models::provider_unavailability_detail_for_account_label(
                "claude",
                Some("claude-otter"),
            )
            .is_some(),
            "failed source must not immediately route back"
        );
        models::clear_claude_provider_unavailability_for_account_label(Some("claude-otter"));
    });
}

#[test]
fn automatic_reset_route_guard_respects_pool_cooldown_and_override() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let provider = agent_failover_fixture(&["gpt-5.4"]);
        let guard = || {
            provider.auto_reset_route_prompt(
                ActiveProvider::Claude,
                "usage exhausted",
                &[],
                &[],
                CompletionMode::Unified { system: "" },
            )
        };
        assert!(guard().is_some());

        record_provider_unavailable_for_account("openai-api", "usage exhausted");
        // Invalidate the fixture memo after changing account availability.
        agent_failover_catalog(
            &provider,
            vec![build_openai_api_key_route("gpt-5.4", true, "")],
        );
        assert!(
            guard().is_none(),
            "cooling-down routes must not block recovery"
        );
        clear_provider_unavailable_for_account("openai-api");
        agent_failover_catalog(
            &provider,
            vec![build_openai_api_key_route("gpt-5.4", true, "")],
        );

        let mut pool = crate::auth::account_pool::AccountPool::load();
        pool.excluded.push("openai-api".into());
        pool.save().unwrap();
        assert!(guard().is_none(), "excluded routes must not block recovery");
        pool.excluded.clear();
        pool.save().unwrap();
        assert!(guard().is_some());

        let mut config = crate::config::Config::load();
        config.provider.auto_reset_only_when_no_routes = false;
        config.save().unwrap();
        agent_failover_catalog(
            &provider,
            vec![build_openai_api_key_route("gpt-5.4", true, "")],
        );
        assert!(guard().is_none(), "explicit reset-first override wins");
        config.provider.auto_reset_before_priority = Some(4);
        config.save().unwrap();
        agent_failover_catalog(
            &provider,
            vec![build_openai_api_key_route("gpt-5.4", true, "")],
        );
        for (priority, route_first) in [(3, true), (4, false), (5, false)] {
            pool.set_priority("openai-api", priority);
            pool.save().unwrap();
            assert_eq!(guard().is_some(), route_first, "priority {priority}");
            assert!(agent_failover_target(&provider, 0, "usage exhausted").is_some());
        }
    });
}

#[test]
fn automatic_reset_route_guard_preserves_same_provider_account_rotation() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let (provider, _attempts, _cleanup) = account_routing_fixture(&[]);
        let prompt = provider
            .auto_reset_route_prompt(
                ActiveProvider::OpenAI,
                "usage exhausted",
                &[],
                &[],
                CompletionMode::Unified { system: "" },
            )
            .expect("another saved login should preserve the earned reset");
        assert!(
            prompt
                .target_route
                .unwrap()
                .starts_with("openai-oauth@openai-fox:")
        );
    });
}
