// Purpose: Test how usage of bound local calls is measured, and hold the shared provider fixture.
// Invariants: Only the final usage of the current root call is committed.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/worker_callback_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/refusals.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/route_receipts.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/worker_rpcs.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_stream [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
//! A real client, gateway, reverse worker and registry. Only the SDK is scripted.
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, NativeToolResult, NativeToolResultSender};
use futures::StreamExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

#[path = "worker_callback_tests/refusals.rs"]
mod refusals;
#[path = "worker_callback_tests/route_receipts.rs"]
mod route_receipts;
#[path = "worker_callback_tests/worker_rpcs.rs"]
mod worker_rpcs;

#[derive(Clone)]
struct Sdk {
    transport: &'static str,
    sender: NativeToolResultSender,
    replies: Arc<Mutex<Option<mpsc::Receiver<NativeToolResult>>>>,
    calls: Arc<AtomicUsize>,
    duplicate: bool,
}

#[async_trait::async_trait]
impl Provider for Sdk {
    fn name(&self) -> &str {
        self.transport
    }
    fn display_name(&self) -> String {
        "SDK profile".into()
    }
    fn model(&self) -> String {
        "sdk-test".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.sender.clone())
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut rx = self
            .replies
            .lock()
            .unwrap()
            .take()
            .context("repeated SDK inference")?;
        let duplicate = self.duplicate;
        Ok(Box::pin(async_stream::try_stream! {
            yield StreamEvent::ServingRoute { model: "sdk-test".into(), auth_method: jcode_provider_core::ServingAuth::ApiKey };
            yield StreamEvent::ResolvedModel { model: "sdk-actual".into() };
            yield StreamEvent::UpstreamProvider { provider: "Compute".into() };
            // Local metadata is never relayed as a charge or a transport override.
            yield StreamEvent::MeteredCost(Some(123));
            yield StreamEvent::InputIncludesCache(false);
            yield usage(Some(15), Some(1), Some(6), None);
            yield StreamEvent::NativeToolCall {
                request_id:"one".into(), tool_name:"write".into(),
                input:serde_json::json!({"file_path":"callback.txt","content":"first"}),
            };
            let first = rx.recv().await.context("no first result")?;
            if first.request_id != "one" || first.is_error || first.result.output.is_none() {
                Err(anyhow::anyhow!("invalid write receipt: {first:?}"))?;
            }
            if duplicate {
                yield StreamEvent::NativeToolCall {
                    request_id:"one".into(),tool_name:"write".into(),
                    input:serde_json::json!({"file_path":"callback.txt","content":"second"}),
                };
            } else {
                yield StreamEvent::NativeToolCall {
                    request_id:"two".into(), tool_name:"read".into(),
                    input:serde_json::json!({"file_path":"nonexistent.txt"}),
                };
                let second = rx.recv().await.context("no second result")?;
                if second.request_id != "two" || !second.is_error || second.result.error.is_none() {
                    Err(anyhow::anyhow!("invalid error receipt: {second:?}"))?;
                }
            }
            yield StreamEvent::TextDelta("both receipts verified".into());
            yield StreamEvent::MessageEnd { stop_reason: Some("end_turn".into()) };
            yield usage(Some(15), Some(2), Some(4), Some(0));
        }))
    }
}

fn local_provider(transport: &'static str) -> Arc<dyn Provider> {
    Arc::new(Sdk {
        transport,
        sender: mpsc::channel(1).0,
        replies: Default::default(),
        calls: Default::default(),
        duplicate: false,
    })
}

fn usage(
    input: Option<u64>,
    output: Option<u64>,
    read: Option<u64>,
    write: Option<u64>,
) -> StreamEvent {
    StreamEvent::TokenUsage {
        input_tokens: input,
        output_tokens: output,
        cache_read_input_tokens: read,
        cache_creation_input_tokens: write,
    }
}

fn end() -> StreamEvent {
    StreamEvent::MessageEnd { stop_reason: None }
}

fn stage_call(
    binding: &Binding,
    coordinator: bool,
    events: impl IntoIterator<Item = StreamEvent>,
) -> Result<InferenceObserver> {
    let (provider, observer) = bound_inference_provider(&binding.0, "bound", coordinator)?;
    let observe = observer.observe(provider.as_ref());
    for event in events {
        observe(&Ok(event));
    }
    Ok(observer)
}

#[test]
fn final_usage_belongs_only_to_the_current_bound_root() -> Result<()> {
    let local = local_provider("callback-test");
    let binding = Binding::new("bound", &local, watch::channel(WorkerRoute::default()).0);
    let measured = |root, n| stage_call(&binding, root, [usage(None, Some(n), None, None), end()]);
    let stale = measured(true, 111)?;
    let current = measured(true, 2)?;
    // A fork and a legacy worker both lack coordinator scope.
    let fork = measured(false, 333)?;
    assert!(binding.response_usage().is_none());
    assert!(current.finish(|| true));
    assert!(fork.finish(|| true));
    stale.observe(local.as_ref())(&Ok(usage(Some(999), None, None, None)));
    assert!(stale.finish(|| true));
    assert!(bound_inference_provider(&binding.0, "other", true).is_err());
    reset_response_usage(&binding.0, "other");
    assert_eq!(
        binding.response_usage().and_then(|u| u.output_tokens),
        Some(2)
    );

    let silent = stage_call(&binding, true, [end()])?;
    assert!(binding.response_usage().is_none());
    assert!(silent.finish(|| true));
    assert!(binding.response_usage().is_none());

    assert!(measured(true, 4)?.finish(|| true));
    reset_response_usage(&binding.0, "bound");
    assert!(binding.response_usage().is_none());
    let before_handoff = measured(true, 5)?;
    reset_response_usage(&binding.0, "bound");
    assert!(before_handoff.finish(|| true));
    assert!(binding.response_usage().is_none());

    let expired = measured(true, 6)?;
    let key = binding.0.clone();
    drop(binding);
    assert!(expired.finish(|| true));
    assert!(bound_inference_provider(&key, "bound", true).is_err());
    Ok(())
}

#[test]
fn final_usage_merges_partial_corrections_with_the_bound_layout_only() -> Result<()> {
    for (transport, layout) in [
        ("openai", Some(true)),
        ("anthropic", Some(false)),
        ("private", None),
    ] {
        let local = local_provider(transport);
        let binding = Binding::new("bound", &local, watch::channel(WorkerRoute::default()).0);
        let root = stage_call(
            &binding,
            true,
            [
                usage(Some(12), None, Some(3), None),
                StreamEvent::ResolvedModel {
                    model: "claude-future".into(),
                },
                StreamEvent::InputIncludesCache(layout != Some(true)),
                usage(None, Some(2), None, None),
                end(),
                usage(Some(12), Some(4), Some(0), None),
                usage(Some(12), Some(2), Some(3), Some(1)),
                usage(Some(0), Some(0), None, None),
            ],
        )?;
        assert!(root.finish(|| true));
        assert_eq!(
            binding.response_usage(),
            Some(ResponseUsage {
                input_tokens: Some(12),
                output_tokens: Some(4),
                cache_read_input_tokens: Some(0),
                cache_creation_input_tokens: None,
                input_includes_cache: layout,
            })
        );
        assert!(
            stage_call(&binding, true, [usage(None, None, None, None), end()])?.finish(|| true)
        );
        assert!(binding.response_usage().is_none());
        let zero = stage_call(&binding, true, [usage(Some(0), Some(0), None, None), end()])?;
        assert!(zero.finish(|| true));
        let measured = binding.response_usage().context("missing measured zero")?;
        assert_eq!(
            (measured.input_tokens, measured.output_tokens),
            (Some(0), Some(0))
        );
    }
    Ok(())
}

#[test]
fn rollback_and_changed_serving_route_discard_every_earlier_counter() -> Result<()> {
    let local = local_provider("anthropic");
    let binding = Binding::new("bound", &local, watch::channel(WorkerRoute::default()).0);
    for reset in [
        StreamEvent::RetryRollback { attempt: 1, max: 2 },
        StreamEvent::ServingRoute {
            model: "gpt-future".into(),
            auth_method: jcode_provider_core::ServingAuth::ApiKey,
        },
    ] {
        let previous = usage(Some(7), Some(8), Some(9), Some(10));
        let silent = stage_call(&binding, true, [previous.clone(), reset.clone(), end()])?;
        assert!(silent.finish(|| true));
        assert!(binding.response_usage().is_none());
        let partial = stage_call(
            &binding,
            true,
            [previous, reset, usage(None, None, None, Some(0)), end()],
        )?;
        assert!(partial.finish(|| true));
        assert_eq!(
            binding.response_usage(),
            Some(ResponseUsage {
                cache_creation_input_tokens: Some(0),
                input_includes_cache: Some(false),
                ..Default::default()
            })
        );
    }
    Ok(())
}

#[test]
fn incomplete_failed_or_cancelled_calls_never_commit_usage() -> Result<()> {
    let local = local_provider("openai");
    let binding = Binding::new("bound", &local, watch::channel(WorkerRoute::default()).0);
    let count = || usage(Some(1), None, None, None);
    let completed = || stage_call(&binding, true, [count(), end()]);
    drop(completed()?);
    assert!(binding.response_usage().is_none());
    assert!(!completed()?.finish(|| false));
    assert!(binding.response_usage().is_none());
    assert!(stage_call(&binding, true, [count()])?.finish(|| true));
    assert!(binding.response_usage().is_none());
    for error in [
        Ok(StreamEvent::MessageEnd {
            stop_reason: Some("cancelled".into()),
        }),
        Ok(StreamEvent::Error {
            message: "failed".into(),
            retry_after_secs: None,
        }),
        Err(anyhow::anyhow!("stream failed")),
    ] {
        let root = completed()?;
        root.observe(local.as_ref())(&error);
        assert!(root.finish(|| true));
        assert!(binding.response_usage().is_none());
    }
    Ok(())
}

fn bound_worker(local: &Arc<dyn Provider>) -> ServerlessGatewayProvider {
    let provider = ServerlessGatewayProvider {
        inference: Some(local.clone()),
        gateway_url: String::new(),
        grant: String::new(),
        grant_lifecycle: None,
        selection: Mutex::new(exact_route::Selection::new("worker".into())),
        execution: exec_worker::ExecutionWorker::new(Default::default()),
        serving: Default::default(),
        interrupts: Default::default(),
    };
    provider.set_session_id("bound");
    provider
}
