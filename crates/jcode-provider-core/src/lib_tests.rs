// Purpose: Test partial completion failures, retry accounting, catalog snapshots, reference costs and HTTP clients through the public crate.
// Invariants: Retry rollback removes stale usage and model identity. Errors preserve the partial counters and source chain.
// Outbound module/file tree:
// crates/jcode-provider-core/src/lib_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_pricing.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use anyhow::Result;
use async_trait::async_trait;
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use std::sync::Arc;

#[derive(Clone, Default)]
struct SimpleFailureProvider {
    error_event: bool,
    fail: bool,
    resolved_model: Option<String>,
    retry: bool,
    refusal: bool,
    model_reads: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Provider for SimpleFailureProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let mut events = vec![
            Ok(StreamEvent::UpstreamProvider {
                provider: "upstream".into(),
            }),
            Ok(StreamEvent::TextDelta("partial".into())),
            Ok(StreamEvent::InputIncludesCache(true)),
            Ok(StreamEvent::TokenUsage {
                input_tokens: Some(42),
                output_tokens: None,
                cache_read_input_tokens: Some(12),
                cache_creation_input_tokens: None,
            }),
        ];
        if self.refusal {
            events.insert(
                2,
                Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("refusal".into()),
                }),
            );
        }
        if self.retry {
            // A delayed older snapshot must not reclassify the cache or
            // rewind the input count before this attempt is archived.
            events.push(Ok(StreamEvent::TokenUsage {
                input_tokens: Some(40),
                output_tokens: None,
                cache_read_input_tokens: Some(1),
                cache_creation_input_tokens: Some(3),
            }));
            events.push(Ok(StreamEvent::ResolvedModel {
                model: "discarded-model".into(),
            }));
            events.push(Ok(StreamEvent::RetryRollback { attempt: 1, max: 2 }));
            events.push(Ok(StreamEvent::TextDelta("retried".into())));
            events.push(Ok(StreamEvent::TokenUsage {
                input_tokens: Some(9),
                output_tokens: None,
                cache_read_input_tokens: None,
                cache_creation_input_tokens: None,
            }));
            events.push(Ok(StreamEvent::TokenUsage {
                input_tokens: Some(0),
                output_tokens: None,
                cache_read_input_tokens: None,
                cache_creation_input_tokens: Some(2),
            }));
        }
        // Actual identity can arrive after usage.
        if let Some(model) = &self.resolved_model {
            events.push(Ok(StreamEvent::ResolvedModel {
                model: model.clone(),
            }));
            events.push(Ok(StreamEvent::ResolvedModel { model: "  ".into() }));
        }
        if self.fail {
            events.push(if self.error_event {
                Ok(StreamEvent::Error {
                    message: "stream failed".into(),
                    retry_after_secs: None,
                })
            } else {
                Err(anyhow::Error::new(std::io::Error::other("stream failed")))
            });
        } else {
            events.push(Ok(StreamEvent::TokenUsage {
                input_tokens: None,
                output_tokens: Some(7),
                cache_read_input_tokens: None,
                cache_creation_input_tokens: None,
            }));
        }
        Ok(Box::pin(futures::stream::iter(events)))
    }

    fn name(&self) -> &str {
        "route"
    }
    fn model(&self) -> String {
        if self
            .model_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            == 0
        {
            "requested-alias".into()
        } else {
            "test-model".into()
        }
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[tokio::test]
async fn simple_completion_refusal_drains_late_counts_but_does_not_poison_a_retry() {
    for retry in [false, true] {
        let provider = SimpleFailureProvider {
            refusal: true,
            retry,
            resolved_model: Some("actual".into()),
            ..Default::default()
        };
        let result = provider
            .complete_simple_with_usage("prompt", "system")
            .await;
        if retry {
            let (text, usage) = result.unwrap();
            assert_eq!(text, "retried");
            assert_eq!(usage.rolled_back_attempts[0].input_tokens, Some(42));
            assert_eq!(usage.input_includes_cache, None);
        } else {
            let error = result.unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("guardrail (stop_reason=refusal)")
            );
            let failure = error.downcast_ref::<SimpleCompletionError>().unwrap();
            let usage = &failure.usage;
            assert_eq!(usage.request_provider.as_deref(), Some("route"));
            assert_eq!(usage.resolved_model.as_deref(), Some("actual"));
            assert_eq!(usage.input_includes_cache, Some(true));
            assert_eq!(
                (usage.input_tokens, usage.output_tokens),
                (Some(42), Some(7))
            );
        }
    }
}

#[tokio::test]
async fn simple_completion_failure_preserves_partial_usage_and_source() {
    let provider = SimpleFailureProvider {
        error_event: false,
        fail: true,
        ..Default::default()
    };
    let error = provider
        .complete_simple_with_usage("prompt", "system")
        .await
        .unwrap_err()
        .context("caller context");
    let failure = error.downcast_ref::<SimpleCompletionError>().unwrap();
    assert_eq!(failure.usage.input_tokens, Some(42));
    assert_eq!(failure.usage.output_tokens, None);
    assert_eq!(failure.usage.cache_read_input_tokens, Some(12));
    assert_eq!(failure.provider, "route");
    assert_eq!(failure.model, "requested-alias");
    assert_eq!(
        failure.usage.requested_model.as_deref(),
        Some("requested-alias")
    );
    assert_eq!(failure.usage.resolved_model, None);
    assert!(
        error
            .chain()
            .any(|source| source.downcast_ref::<std::io::Error>().is_some())
    );
}

#[tokio::test]
async fn simple_completion_error_event_is_not_success() {
    let provider = SimpleFailureProvider {
        error_event: true,
        fail: true,
        ..Default::default()
    };
    let error = provider
        .complete_simple_with_usage("prompt", "system")
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "stream failed");
    assert_eq!(
        error
            .downcast_ref::<SimpleCompletionError>()
            .unwrap()
            .usage
            .input_tokens,
        Some(42)
    );
    assert!(provider.complete_simple("prompt", "system").await.is_err());
}

#[tokio::test]
async fn simple_completion_success_returns_usage_once() {
    let provider = SimpleFailureProvider {
        error_event: false,
        fail: false,
        ..Default::default()
    };
    let (text, usage) = provider
        .complete_simple_with_usage("prompt", "system")
        .await
        .unwrap();
    assert_eq!(text, "partial");
    assert_eq!(usage.input_tokens, Some(42));
    assert_eq!(usage.output_tokens, Some(7));
    assert_eq!(usage.requested_model.as_deref(), Some("requested-alias"));
    assert_eq!(usage.resolved_model, None);
}

#[tokio::test]
async fn simple_completion_preserves_alias_and_late_actual_model_on_success_and_failure() {
    for fail in [false, true] {
        let provider = SimpleFailureProvider {
            fail,
            resolved_model: Some(" actual-snapshot ".into()),
            ..Default::default()
        };
        let result = provider
            .complete_simple_with_usage("prompt", "system")
            .await;
        let usage = match result {
            Ok((_, usage)) => usage,
            Err(error) => error
                .downcast_ref::<SimpleCompletionError>()
                .unwrap()
                .usage
                .clone(),
        };
        assert_eq!(usage.requested_model.as_deref(), Some("requested-alias"));
        assert_eq!(usage.resolved_model.as_deref(), Some("actual-snapshot"));
        assert_eq!(usage.input_tokens, Some(42));
    }
}

#[tokio::test]
async fn simple_completion_retry_keeps_measured_attempts_separate_on_success_and_failure() {
    for (fail, error_event, resolved) in [
        (false, false, None),
        (false, false, Some("retry-model")),
        (true, false, Some("retry-model")),
        (true, true, None),
    ] {
        let provider = SimpleFailureProvider {
            retry: true,
            fail,
            error_event,
            resolved_model: resolved.map(str::to_owned),
            ..Default::default()
        };
        let result = provider
            .complete_simple_with_usage("prompt", "system")
            .await;
        let usage = if fail {
            let error = result.unwrap_err().context("caller context");
            let failure = error.downcast_ref::<SimpleCompletionError>().unwrap();
            assert_eq!(failure.provider, "route");
            failure.usage.clone()
        } else {
            let (text, usage) = result.unwrap();
            assert_eq!(text, "retried");
            usage
        };
        assert_eq!(usage.input_tokens, Some(9));
        assert_eq!(usage.output_tokens, (!fail).then_some(7));
        assert_eq!(usage.cache_read_input_tokens, None);
        assert_eq!(usage.cache_creation_input_tokens, Some(2));
        assert_eq!(usage.request_provider.as_deref(), Some("route"));
        assert_eq!(usage.input_includes_cache, None);
        assert_eq!(usage.requested_model.as_deref(), Some("requested-alias"));
        assert_eq!(usage.resolved_model.as_deref(), resolved);

        let mut attempts = usage.measured_attempts();
        let first = attempts.next().unwrap();
        assert_eq!(first.input_tokens, Some(42));
        assert_eq!(first.output_tokens, None);
        assert_eq!(first.cache_read_input_tokens, Some(12));
        assert_eq!(first.cache_creation_input_tokens, None);
        assert_eq!(first.request_provider.as_deref(), Some("route"));
        assert_eq!(first.input_includes_cache, Some(true));
        assert_eq!(first.requested_model.as_deref(), Some("requested-alias"));
        assert_eq!(first.resolved_model.as_deref(), Some("discarded-model"));
        assert_eq!(attempts.next(), Some(&usage));
        assert_eq!(attempts.next(), None);
    }
}

#[test]
fn simple_completion_usage_keeps_latest_reported_values() {
    let mut usage = SimpleCompletionUsage::default();
    assert!(usage.is_empty());
    // Start event: input only.
    usage.observe(Some(1_000), None, Some(700), None);
    // Final event: output and a refreshed input snapshot.
    usage.observe(Some(1_050), Some(90), None, Some(12));
    assert_eq!(usage.input_tokens, Some(1_050));
    assert_eq!(usage.output_tokens, Some(90));
    assert_eq!(usage.cache_read_input_tokens, Some(700));
    assert_eq!(usage.cache_creation_input_tokens, Some(12));
    assert!(!usage.is_empty());
}

#[test]
fn metered_estimate_computes_reference_cost() {
    let estimate = RouteCheapnessEstimate::metered(
        RouteCostSource::Heuristic,
        RouteCostConfidence::Low,
        2_000_000,
        8_000_000,
        None,
        None,
    );
    assert_eq!(estimate.estimated_reference_cost_micros, Some(90_000));
}

#[test]
fn shared_http_client_reuses_builder() {
    let _a = shared_http_client();
    let _b = shared_http_client();
}

#[test]
fn fresh_transport_client_builds_distinct_clients() {
    // Each call must produce a brand-new client (new connection pool), not
    // a cached one: the whole point is that a retry after a transport
    // fault (e.g. TLS BadRecordMac) never reuses a possibly-poisoned
    // pooled connection.
    let _a = fresh_transport_client();
    let _b = fresh_transport_client();
}

#[test]
fn canonical_user_agent_identifies_jcode() {
    assert!(JCODE_USER_AGENT.starts_with("jcode/"));
}

struct SnapshotTestProvider;

#[async_trait]
impl Provider for SnapshotTestProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        unreachable!("snapshot test does not call complete")
    }

    fn name(&self) -> &str {
        "snapshot-provider"
    }

    fn model(&self) -> String {
        "snapshot-model".to_string()
    }

    fn available_models_display(&self) -> Vec<String> {
        vec!["snapshot-model".to_string()]
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        vec![ModelRoute {
            catalog_metadata: None,
            model: "snapshot-model".to_string(),
            provider: "Snapshot".to_string(),
            api_method: "snapshot-api".to_string(),
            available: true,
            detail: "test route".to_string(),
            usage: None,
            cheapness: None,
        }]
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(SnapshotTestProvider)
    }
}

#[test]
fn model_catalog_snapshot_materializes_provider_catalog_contract() {
    assert_eq!(SnapshotTestProvider.catalog_sharing_identity(), None);
    let snapshot = ModelCatalogSnapshot::from_provider(&SnapshotTestProvider);

    assert_eq!(snapshot.provider_name.as_deref(), Some("snapshot-provider"));
    assert_eq!(snapshot.provider_model.as_deref(), Some("snapshot-model"));
    assert_eq!(snapshot.available_models, ["snapshot-model"]);
    assert!(snapshot.has_routes());
    assert_eq!(snapshot.model_routes[0].api_method, "snapshot-api");
}
