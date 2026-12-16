// Purpose: Check browser model quota isolation and early OpenAI usage resets.
// Invariants: Browser models bypass account usage gates. Confirmed recovery clears the exhausted mark and allows the resumed request.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]

//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[test]
fn chatgpt_web_model_is_not_gated_by_openai_account_usage() {
    with_account_failover_env(|| {
        crate::usage::reset_openai_exhaustion_revalidation_for_tests();
        assert_eq!(store_openai_accounts(1), ["openai-otter"]);
        let world = Arc::new(FakeAccountWorld::default());
        let a = account_session(&world, "A", ActiveProvider::OpenAI, false);
        let rt = enter_test_runtime();

        crate::provider::account_failover::record_account_exhausted(
            AccountProviderKind::OpenAi,
            "openai-otter",
            Some(chrono::Utc::now().timestamp() + 5 * 3600),
        );
        record_provider_unavailable_for_account_label(
            "openai",
            Some("openai-otter"),
            "openai-otter is out of usage",
        );
        crate::usage::store_openai_usage_for_label_for_tests(
            "openai-otter",
            crate::usage::OpenAIUsageData {
                hard_limit_reached: true,
                fetched_at: Some(std::time::Instant::now()),
                ..Default::default()
            },
        );
        assert!(
            complete_text(&rt, &a).is_err(),
            "an account-backed model is still skipped"
        );

        a.openai_provider()
            .expect("openai runtime")
            .set_model(CHATGPT_WEB_MODEL)
            .expect("select web model");
        complete_text(&rt, &a).expect("the web model is sent despite the account limit");
        assert_eq!(world.labels_for("A").len(), 1);
        crate::usage::forget_openai_usage_for_label_for_tests("openai-otter");
    });
}

#[test]
fn openai_early_reset_clears_usage_limit_mark_and_resume_is_sent() {
    with_account_failover_env(|| {
        crate::usage::reset_openai_exhaustion_revalidation_for_tests();
        let labels = store_openai_accounts(1);
        assert_eq!(labels, ["openai-otter"]);
        let world = Arc::new(FakeAccountWorld::default());
        let a = account_session(&world, "A", ActiveProvider::OpenAI, false);
        let rt = enter_test_runtime();

        // The limit was hit with a reset hours away, exactly as in the logs.
        let far_reset = chrono::Utc::now().timestamp() + 5 * 3600;
        crate::provider::account_failover::record_account_exhausted(
            AccountProviderKind::OpenAi,
            "openai-otter",
            Some(far_reset),
        );
        record_provider_unavailable_for_account_label(
            "openai",
            Some("openai-otter"),
            "openai-otter is out of usage",
        );
        crate::usage::store_openai_usage_for_label_for_tests(
            "openai-otter",
            crate::usage::OpenAIUsageData {
                hard_limit_reached: true,
                fetched_at: Some(std::time::Instant::now()),
                ..Default::default()
            },
        );
        assert!(
            complete_text(&rt, &a).is_err(),
            "while really exhausted the request is still skipped"
        );
        assert!(world.labels_for("A").is_empty());

        // A partial or failed snapshot must not be read as "open again".
        crate::usage::store_openai_usage_for_label_for_tests(
            "openai-otter",
            crate::usage::OpenAIUsageData {
                fetched_at: Some(std::time::Instant::now()),
                last_error: Some("API error (500)".to_string()),
                ..Default::default()
            },
        );
        assert!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::OpenAi,
                "openai-otter"
            )
            .is_some(),
            "an error snapshot proves nothing"
        );

        // Fresh usage after the early reset: weekly 0%, ordinary use allowed.
        crate::usage::store_openai_usage_for_label_for_tests(
            "openai-otter",
            crate::usage::OpenAIUsageData {
                seven_day: Some(crate::usage::OpenAIUsageWindow {
                    name: "7-day window".to_string(),
                    usage_ratio: 0.0,
                    resets_at: None,
                }),
                fetched_at: Some(std::time::Instant::now()),
                ..Default::default()
            },
        );
        assert_eq!(
            crate::provider::account_failover::account_exhausted(
                AccountProviderKind::OpenAi,
                "openai-otter"
            ),
            None,
            "fresh usage that confirms the reset must clear the mark"
        );
        assert_eq!(
            provider_unavailability_detail_for_account_label("openai", Some("openai-otter")),
            None,
            "and the provider cooldown"
        );
        assert_eq!(
            complete_text(&rt, &a).expect("the resume must be sent after the reset"),
            "hi from openai-otter"
        );
        assert_eq!(world.labels_for("A"), ["openai-otter"]);
        crate::usage::forget_openai_usage_for_label_for_tests("openai-otter");
    });
}
