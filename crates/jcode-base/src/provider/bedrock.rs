// Purpose: Expose the Bedrock runtime and its credential and region settings to the base crate.
// Invariants: The provider implementation and environment names come from jcode-provider-bedrock.
// Outbound module/file tree:
// crates/jcode-base/src/provider/bedrock.rs
// └── crates/jcode-provider-bedrock/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/bedrock_placeholder_default_tests.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs

pub use jcode_provider_bedrock::{API_KEY_ENV, BedrockProvider, ENV_FILE, REGION_ENV};

/// All live Bedrock entry points, including provider-doctor, share this
/// provider-owned terminal hook. Catalog-only construction needs no ledger.
pub fn metered_provider() -> BedrockProvider {
    BedrockProvider::new().with_usage_recorder(record_usage)
}

fn record_usage(
    model: String,
    report: jcode_provider_core::SimpleCompletionUsage,
) -> futures::future::BoxFuture<'static, Option<crate::message::StreamEvent>> {
    use crate::provider_activity::{ResponseUsage, UsageDestination};
    Box::pin(async move {
        UsageDestination::ApiKey("bedrock".into())
            .record(
                &model,
                None,
                ResponseUsage {
                    input: report.input_tokens,
                    output: report.output_tokens,
                    read: report.cache_read_input_tokens,
                    write: report.cache_creation_input_tokens,
                    ttls: None,
                },
            )
            .await
    })
}

#[cfg(test)]
mod tests {
    use super::record_usage;
    use crate::message::StreamEvent;
    #[test]
    fn bedrock_terminal_ledger_keeps_cache_tokens_disjoint() {
        super::super::tests::with_clean_provider_test_env(|| {
            crate::model_pricing::save_test_cache(&[(
                "amazon-bedrock",
                "profile.actual",
                crate::model_pricing::ModelCost {
                    input_usd_per_mtok: 2.0,
                    output_usd_per_mtok: 10.0,
                    cache_read_usd_per_mtok: Some(0.2),
                    cache_write_usd_per_mtok: Some(2.5),
                },
            )]);
            let mut report = jcode_provider_core::SimpleCompletionUsage::default();
            report.observe(Some(10_000), Some(1_000), Some(50_000), Some(20_000));
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            assert!(matches!(
                rt.block_on(record_usage("profile.actual".into(), report.clone())),
                Some(StreamEvent::MeteredCost(Some(90_000_000)))
            ));
            assert!(matches!(
                rt.block_on(record_usage("no-rate".into(), report)),
                Some(StreamEvent::MeteredCost(None))
            ));
            let spend = crate::provider_activity::spend_snapshot("bedrock").unwrap();
            assert!((spend.all_time_usd - 0.09).abs() < 1e-12);
            assert_eq!(spend.all_time_unpriced_requests, 1);
        });
    }
}
