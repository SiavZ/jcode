// Purpose: Classify the serving credential, choose endpoint limits and retry a streaming request within bounded attempts.
// Invariants: Roll back partial output before replay and stop waiting when the receiving channel closes.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/quota_tests.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/stream_recovery.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
use super::*;
use jcode_base::provider_activity::{self, AttemptUsage, UsageDestination};
use jcode_provider_core::ServingAuth;

mod attempt;
mod retry_policy;
use attempt::stream_response;
use retry_policy::*;

impl OpenRouterProvider {
    pub(crate) fn usage_destination(&self, auth: &ProviderAuth) -> Option<UsageDestination> {
        let method = access_method(auth, &self.api_base);
        let id = self.profile_id.as_deref().unwrap_or("openai-compatible");
        if !matches!(method, ServingAuth::ApiKey | ServingAuth::EntraId)
            || provider_activity::subscription_profile(id)
            || (id == "zai" && self.api_base.contains("/coding/"))
            || jcode_base::model_pricing::api_base_is_local(&self.api_base)
        {
            return None;
        }
        let key = if self.builtin_azure {
            "azure-openai".to_owned()
        } else if self.supports_provider_features && self.profile_id.is_none() {
            "openrouter".to_owned()
        } else {
            provider_activity::profile_source_key(id)
        };
        Some(UsageDestination::ApiKey(key))
    }
}

fn access_method(auth: &ProviderAuth, api_base: &str) -> jcode_provider_core::ServingAuth {
    use jcode_base::subscription_catalog::{DEFAULT_JCODE_API_BASE, JCODE_API_KEY_ENV};
    match auth {
        ProviderAuth::None { .. } => ServingAuth::NoAuth,
        ProviderAuth::GrokCli { .. } => ServingAuth::Oidc,
        ProviderAuth::AzureEntra { .. } => ServingAuth::EntraId,
        ProviderAuth::AuthorizationBearer { label, .. }
        | ProviderAuth::HeaderValue { label, .. }
            if label == jcode_base::auth::muse::API_KEY_ENV
                || (label.eq_ignore_ascii_case(JCODE_API_KEY_ENV)
                    && api_base.trim_end_matches('/') == DEFAULT_JCODE_API_BASE) =>
        {
            ServingAuth::Subscription
        }
        ProviderAuth::AuthorizationBearer { .. } | ProviderAuth::HeaderValue { .. } => {
            ServingAuth::ApiKey
        }
    }
}

// VSLLM can accept a request while its selected upstream channel remains
// silent. Avoid multiplying a five-minute idle budget by eight attempts.
fn vsllm_endpoint(api_base: &str) -> bool {
    reqwest::Url::parse(api_base)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host == "vsllm.cc" || host == "www.vsllm.cc")
}

fn endpoint_idle_timeout(api_base: &str, configured: std::time::Duration) -> std::time::Duration {
    if vsllm_endpoint(api_base) {
        configured.min(std::time::Duration::from_secs(60))
    } else {
        configured
    }
}

fn endpoint_attempt_limit(api_base: &str, configured: u32) -> u32 {
    if vsllm_endpoint(api_base) {
        configured.clamp(1, 2)
    } else {
        configured.max(1)
    }
}

#[cfg(test)]
mod vsllm_timeout_tests {
    use super::*;

    #[test]
    fn stalled_vsllm_channels_have_bounded_waits_for_named_and_builtin_profiles() {
        let configured = std::time::Duration::from_secs(300);
        assert_eq!(
            endpoint_idle_timeout("https://vsllm.cc/v1", configured).as_secs(),
            60
        );
        assert_eq!(endpoint_attempt_limit("https://vsllm.cc/v1", 8), 2);
        assert_eq!(
            endpoint_idle_timeout("https://vsllm.cc/v1", std::time::Duration::from_secs(25))
                .as_secs(),
            25
        );
        for url in ["https://other.test/v1", "https://vsllm.cc.other.test/v1"] {
            assert_eq!(endpoint_idle_timeout(url, configured), configured);
            assert_eq!(endpoint_attempt_limit(url, 8), 8);
        }
    }
}

// Only the official Chat Completions endpoint may replace its own implicit
// output limit. Explicit limits from the environment or extra_body always win.
fn can_adjust_default_limit(api_base: &str, request: &Value) -> bool {
    api_base == DEFAULT_API_BASE
        && request.get("stream").and_then(Value::as_bool) == Some(true)
        && ["max_tokens", "max_completion_tokens", "max_output_tokens"]
            .iter()
            .all(|key| request.get(*key).is_none())
}

/// Parse only OpenRouter's rejection of an oversized output reservation, not
/// arbitrary numbers in a billing error, echoed prompt, or streamed event.
fn affordable_output_limit(body: &str) -> Option<u32> {
    let Ok(response) = serde_json::from_str::<Value>(body) else {
        return None;
    };
    let error = response.get("error")?;
    if let Some(code) = error.get("code")
        && code != 402
        && code != "402"
    {
        return None;
    }
    let message = error.get("message")?.as_str()?.to_ascii_lowercase();
    let (requested, rest) = message
        .trim()
        .strip_prefix(CREDIT_LIMIT_MESSAGE)?
        .strip_prefix(". you requested up to ")?
        .split_once(" tokens, but can only afford ")?;
    let affordable = rest
        .split_once(". ")
        .map_or(rest, |(count, _)| count)
        .trim_end_matches('.');
    if !requested
        .bytes()
        .chain(affordable.bytes())
        .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let (Ok(requested), Ok(affordable)) = (requested.parse::<u32>(), affordable.parse::<u32>())
    else {
        // Out-of-range reservations cannot authorize a retry.
        return None;
    };
    // Do not spend a tiny remaining allowance on a likely truncated answer,
    // or reserve a large fraction of a new account's balance on a first chat.
    (affordable >= 512 && affordable < requested).then_some(affordable.min(4096))
}

// ============================================================================
// SSE Stream Parser
// ============================================================================

#[expect(
    clippy::too_many_arguments,
    reason = "stream helpers thread transport, auth, request, event channel, and pin state explicitly"
)]
pub(super) async fn run_stream_with_retries(
    client: Client,
    api_base: String,
    auth: ProviderAuth,
    send_openrouter_headers: bool,
    conversation_id: String,
    mut request: Value,
    azure_responses: bool,
    tx: mpsc::Sender<Result<StreamEvent>>,
    provider_pin: Arc<Mutex<Option<ProviderPin>>>,
    model: String,
    responses_api: bool,
    destination: Option<UsageDestination>,
) {
    let mut last_error = None;
    let mut next_retry_delay = None;
    let config = jcode_base::config::config();
    let max_retries = endpoint_attempt_limit(&api_base, config.provider.max_retries);
    let can_adjust_limit = max_retries > 1
        && !azure_responses
        && !responses_api
        && can_adjust_default_limit(&api_base, &request);
    let retry_backoff_cap =
        std::time::Duration::from_secs(config.provider.retry_backoff_cap_secs.max(1));

    for attempt in 0..max_retries {
        // The consumer drops its receiver to cancel the turn (e.g. on Esc or
        // /model switch). Retrying against a closed channel would burn the
        // remaining attempts, backoff waits included, for output nobody
        // will ever read, so stop as soon as cancellation is observed.
        if tx.is_closed() {
            return;
        }
        if attempt > 0 {
            let delay = retry_wait(attempt, next_retry_delay.take(), retry_backoff_cap);
            // Also wake mid-wait: a cancelled turn must not sit out a long
            // rate-limit or exponential backoff before noticing.
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = tx.closed() => return,
            }
            jcode_base::logging::info(&format!(
                "Retrying API request using {} (attempt {}/{})",
                auth.label(),
                attempt + 1,
                max_retries
            ));
        }

        jcode_base::logging::info(&format!(
            "API stream attempt {}/{} over HTTPS transport (model: {}, endpoint: {}, auth: {})",
            attempt + 1,
            max_retries,
            model,
            api_base,
            auth.label()
        ));

        // Track whether this attempt streams replay-visible output so a
        // mid-stream transport fault can roll the partial output back on the
        // consumer before the retry replays the response from the top.
        let (attempt_tx, attempt_guard) =
            jcode_provider_core::attempt_tracker::track_attempt_output(tx.clone());

        // Retries use a fresh unpooled client: the fault that broke attempt N
        // (e.g. TLS BadRecordMac from a corrupting middlebox) may also have
        // poisoned other idle pooled connections opened through the same path,
        // so reusing the shared pool can fail identically. A fresh client
        // guarantees a brand-new TCP+TLS connection.
        let attempt_client = if attempt == 0 {
            client.clone()
        } else {
            jcode_provider_core::fresh_transport_client()
        };

        let mut spend = AttemptUsage::new(
            destination.clone(),
            request["model"].as_str().unwrap_or(&model),
            request["service_tier"].as_str(),
        );
        let result = stream_response(
            attempt_client,
            api_base.clone(),
            auth.clone(),
            send_openrouter_headers,
            &conversation_id,
            &mut request,
            can_adjust_limit && attempt == 0,
            azure_responses,
            attempt_tx.clone(),
            Arc::clone(&provider_pin),
            model.clone(),
            responses_api,
            &mut spend,
        )
        .await;
        // A stream can end at EOF, on cancellation, or with a retryable
        // transport error after reporting real usage. Never carry it over.
        if let Some(receipt) = spend.finish().await {
            // Order an EOF/error receipt after this attempt's counters and
            // before the tracker can publish a rollback to its consumer.
            if attempt_tx.send(Ok(receipt)).await.is_err() {
                jcode_base::logging::debug("Compatible receipt consumer disconnected");
            }
        }
        drop(attempt_tx);
        match result {
            Ok(()) => {
                let _ = attempt_guard.finish().await;
                return;
            }
            Err(e) => {
                let Some(saw_output) = attempt_guard
                    .finish_checked(&tx, Some(&format!("{e:#}")))
                    .await
                else {
                    return;
                };
                // Full anyhow chain ({:#}) so a `.context(...)`-wrapped transport
                // cause (e.g. TLS BadRecordMac) is visible to the classifier.
                // A corrected POST is the last attempt, even if it encounters
                // a transport error after the provider started producing output.
                let adjusted_limit = can_adjust_limit && request.get("max_tokens").is_some();
                if !adjusted_limit && retryable_stream_failure(&e) && attempt + 1 < max_retries {
                    if saw_output {
                        // Partial output already reached the consumer; tell it
                        // to discard the partial attempt so the retried
                        // response replays cleanly instead of duplicating.
                        jcode_base::logging::warn(&format!(
                            "Transient API error after partial output; rolling back partial attempt and retrying: {}",
                            e
                        ));
                        let _ = tx
                            .send(Ok(StreamEvent::RetryRollback {
                                attempt: attempt + 2,
                                max: max_retries,
                            }))
                            .await;
                    } else {
                        jcode_base::logging::info(&format!(
                            "Transient API error, will retry: {}",
                            e
                        ));
                    }
                    next_retry_delay = jcode_provider_core::retry_after::retry_after_from_error(&e);
                    last_error = Some(e);
                    continue;
                }

                let _ = tx.send(Err(e)).await;
                return;
            }
        }
    }

    if let Some(e) = last_error {
        let _ = tx
            .send(Err(anyhow::anyhow!(
                "Failed after {} retries: {}",
                max_retries,
                e
            )))
            .await;
    }
}

#[cfg(test)]
#[path = "azure_retry_tests.rs"]
mod azure_retry_tests;

#[cfg(test)]
#[path = "quota_tests.rs"]
mod quota_tests;

#[cfg(test)]
#[path = "openrouter_retry_tests.rs"]
mod retry_tests;

#[cfg(test)]
mod tests;
