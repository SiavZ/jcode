// Purpose: Capture cumulative native request counters, serving identity and per-attempt charges.
// Invariants: Avoid double counting cumulative frames and preserve unknown costs when usage is incomplete.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
// ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
// ├── crates/jcode-app-core/src/serverless_runtime/turn_usage_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
// └── crates/jcode-app-core/src/serverless_runtime/turn_usage_tests.rs
//! Capture cumulative frames once per native provider request. Never infer usage
//! from relay-supplied messages, transcript size, or the last context window.
use super::native_transport::{Accepted, is_setup};
use crate::{message::StreamEvent, provider::EventStream};
use futures::StreamExt;
use jcode_provider_core::{SimpleCompletionUsage, VaultAccountRoute};
use jcode_serverless::gateway::{
    ResponseUsage, TurnUsage, live_serving_reporter, valid_served_model,
};
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

tokio::task_local! {
    static ATTEMPTS: Arc<Mutex<Vec<Attempt>>>;
    static LIVE_PROVIDER: String;
}

#[derive(Default)]
struct Attempt {
    /// Keep display validation independent of per-attempt pricing.
    model: String,
    served_model: Option<String>,
    served_account: Option<String>,
    tier: Option<String>,
    usage: SimpleCompletionUsage,
    ttls: Option<crate::message::CacheWriteTtls>,
    /// Streamed text/reasoning bytes, for a live output estimate before the
    /// provider reports its final output count. Never used for billing.
    streamed_bytes: u64,
}

pub(super) async fn capture<T>(
    provider: &str,
    model: &str,
    f: impl Future<Output = T>,
) -> (T, TurnUsage, Option<String>) {
    let attempts = Arc::default();
    let result = ATTEMPTS
        .scope(
            Arc::clone(&attempts),
            LIVE_PROVIDER.scope(provider.to_owned(), f),
        )
        .await;
    let attempts = attempts.lock().unwrap_or_else(|e| e.into_inner());
    let account = attempts
        .last()
        .filter(|a| a.served_model.is_some())
        .and_then(|a| a.served_account.clone());
    (result, summarize(provider, model, &attempts), account)
}

/// The gateway executor polls the native stream within `capture`. Keep one
/// snapshot per attempt, merging incremental counters instead of summing frames.
pub(super) fn observe(
    requested: &str,
    route: Option<&VaultAccountRoute>,
    accepted: Accepted,
) -> EventStream {
    let Accepted { stream, model } = accepted;
    let Ok(attempts) = ATTEMPTS.try_with(Arc::clone) else {
        return stream;
    };
    let live_serving = live_serving_reporter(route, Some(&model));
    let requested = requested.to_owned();
    let account = route.map(|r| r.account_key.clone());
    let open = move |served_model: Option<String>| Attempt {
        model: served_model.clone().unwrap_or_else(|| requested.clone()),
        served_model,
        served_account: account.clone(),
        ..Default::default()
    };
    let mut index = {
        let mut a = attempts.lock().unwrap_or_else(|e| e.into_inner());
        a.push(open(Some(model)));
        a.len() - 1
    };
    let mut retry_model = None::<String>;
    let Ok(provider_for_live) = LIVE_PROVIDER.try_with(Clone::clone) else {
        // A stream outside a captured gateway turn has no provider attribution.
        return stream;
    };
    let live = jcode_serverless::gateway::live_usage_reporter();
    let live_text = jcode_serverless::gateway::live_text_reporter();
    let report_live = move |provider: &str, a: &Attempt| {
        if let Some(live) = &live {
            let (input, output) = live_counts(provider, a);
            live(input, output);
        }
    };
    Box::pin(stream.inspect(move |event| {
        let Ok(event) = event else { return };
        // A rollback starts another attempt on the same account. Do not
        // publish its setup (or the previous response's model) until accepted.
        if let Some(model) = retry_model.take_if(|_| {
            !is_setup(event)
                && !matches!(
                    event,
                    StreamEvent::RetryRollback { .. } | StreamEvent::Error { .. }
                )
        }) {
            let mut a = attempts.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(report) = &live_serving {
                report(&model);
            }
            a[index].served_model = Some(model);
        }
        if let (StreamEvent::TextDelta(text), Some(live_text)) = (event, &live_text) {
            live_text(text);
        }
        if let StreamEvent::TextDelta(text) | StreamEvent::ThinkingDelta(text) = event {
            let mut a = attempts.lock().unwrap_or_else(|e| e.into_inner());
            a[index].streamed_bytes += text.len() as u64;
            report_live(&provider_for_live, &a[index]);
            return;
        }
        if !matches!(
            event,
            StreamEvent::ResolvedModel { .. }
                | StreamEvent::ServiceTier { .. }
                | StreamEvent::CacheWriteTtls(_)
                | StreamEvent::TokenUsage { .. }
                | StreamEvent::RetryRollback { .. }
        ) {
            return;
        }
        {
            let mut a = attempts.lock().unwrap_or_else(|e| e.into_inner());
            let attempt = &mut a[index];
            match event {
                StreamEvent::ResolvedModel { model }
                    if !model.trim().is_empty()
                        && model.len() <= 256
                        && !model.chars().any(char::is_control) =>
                {
                    attempt.model.clone_from(model);
                    if valid_served_model(model) {
                        if let Some(pending) = &mut retry_model {
                            pending.clone_from(model);
                        } else {
                            attempt.served_model = Some(model.clone());
                            if let Some(report) = &live_serving {
                                report(model);
                            }
                        }
                    }
                }
                StreamEvent::ServiceTier { tier, .. }
                    if !tier.trim().is_empty() && tier != "auto" =>
                {
                    attempt.tier = Some(tier.clone());
                }
                StreamEvent::CacheWriteTtls(ttls) => attempt.ttls = Some(*ttls),
                StreamEvent::TokenUsage {
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                } => {
                    attempt.usage.observe_cumulative(
                        *input_tokens,
                        *output_tokens,
                        *cache_read_input_tokens,
                        *cache_creation_input_tokens,
                    );
                }
                StreamEvent::RetryRollback { .. } => {
                    let retry = open(None);
                    retry_model = Some(retry.model.clone());
                    a.push(retry);
                    index = a.len() - 1;
                }
                _ => {}
            }
            report_live(&provider_for_live, &a[index]);
        }
    }))
}

/// The current request's live counters for the gateway progress poll.
fn live_counts(provider: &str, a: &Attempt) -> (Option<u64>, Option<u64>) {
    let input = a.usage.prompt(provider).map(|p| p.context());
    let estimate = (a.streamed_bytes > 0).then(|| a.streamed_bytes.div_ceil(4));
    let output = match (a.usage.output_tokens, estimate) {
        (Some(real), Some(est)) => Some(real.max(est)),
        (real, est) => real.or(est),
    };
    (input, output)
}

// Do not scan backward: the final accepted attempt may be silent or sparse.
// The turn aggregate includes earlier requests and rolled-back attempts, but
// only the final response describes the client's current context window.
fn last_response(provider: &str, attempt: &Attempt) -> Option<ResponseUsage> {
    let inclusive = jcode_provider_core::input_includes_cache(provider)?;
    if !matches!(provider, "anthropic" | "openai")
        || !valid_served_model(attempt.served_model.as_deref()?)
        || attempt.usage.is_empty()
    {
        return None;
    }
    let [
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
    ] = attempt.usage.counters();
    Some(ResponseUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
        input_includes_cache: Some(inclusive),
    })
}

fn summarize(provider: &str, model: &str, attempts: &[Attempt]) -> TurnUsage {
    let mut input_tokens = (!attempts.is_empty()).then_some(0u64);
    let mut output_tokens = input_tokens;
    let mut cost = (!attempts.is_empty()).then_some(0.0);
    for a in attempts {
        let prompt = a.usage.prompt(provider).and_then(|p| p.checked_tokens());
        input_tokens = input_tokens.and_then(|n| n.checked_add(prompt?));
        output_tokens = output_tokens.and_then(|n| n.checked_add(a.usage.output_tokens?));
        // API-equivalent list price, even for an OAuth/subscription account.
        let source = match provider {
            "anthropic" => Some("claude:api-key"),
            "openai" => Some("openai:api-key"),
            _ => None,
        };
        cost = cost.and_then(|total| {
            prompt?;
            Some(
                total
                    + crate::provider::pricing::UsagePricing::resolve(
                        source?,
                        &a.model,
                        a.tier.as_deref(),
                    )?
                    .cost_for_report(
                        a.usage.input_tokens?,
                        a.usage.output_tokens?,
                        a.usage.cache_read_input_tokens.unwrap_or(0),
                        a.usage.cache_creation_input_tokens.unwrap_or(0),
                        a.ttls,
                    )?,
            )
        });
    }
    TurnUsage {
        response_usage: attempts.last().and_then(|a| last_response(provider, a)),
        execution_env: None,
        execution_env_local: None,
        // A successful non-inference turn is not evidence that the requested
        // native model ran. Preserve the existing worker telemetry fallback.
        model: attempts
            .last()
            .and_then(|a| a.served_model.as_deref())
            .unwrap_or(if provider == "worker" { model } else { "" })
            .to_owned(),
        tokens: input_tokens.and_then(|n| n.checked_add(output_tokens?)),
        input_tokens,
        output_tokens,
        api_cost_usd: cost.filter(|value| value.is_finite()),
    }
}

#[cfg(test)]
#[path = "turn_usage_tests.rs"]
mod tests;
