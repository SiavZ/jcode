// Purpose: Send authenticated streaming requests and forward events across bounded retry attempts.
// Invariants: Roll back partial output before replay and stop waiting when the receiving channel closes.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/quota_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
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
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/stream_recovery.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
use super::*;
use futures::Stream;
use jcode_base::provider_activity::{self, AttemptUsage, UsageDestination};
use jcode_provider_core::ServingAuth;
use jcode_provider_core::attempt_tracker::while_consumer_open;
use jcode_provider_openrouter::stream::OpenRouterStream;
use std::pin::Pin;

mod retry_policy;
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

#[expect(
    clippy::too_many_arguments,
    reason = "stream helpers thread transport, auth, request, event channel, and pin state explicitly"
)]
async fn stream_response(
    client: Client,
    api_base: String,
    auth: ProviderAuth,
    send_openrouter_headers: bool,
    conversation_id: &str,
    request: &mut Value,
    can_adjust_limit: bool,
    azure_responses: bool,
    tx: mpsc::Sender<Result<StreamEvent>>,
    provider_pin: Arc<Mutex<Option<ProviderPin>>>,
    model: String,
    responses_api: bool,
    spend: &mut AttemptUsage,
) -> Result<()> {
    use jcode_message_types::ConnectionPhase;
    let _ = tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::SendingRequest,
        }))
        .await;
    let connect_start = std::time::Instant::now();
    let stream_idle_timeout =
        endpoint_idle_timeout(&api_base, jcode_base::provider::stream_idle_timeout());

    let route = if azure_responses || responses_api {
        "responses"
    } else {
        "chat/completions"
    };
    let request_kind = if azure_responses {
        "Azure OpenAI Responses"
    } else {
        "OpenAI-compatible chat"
    };
    let url = format!("{}/{}", api_base, route);
    let mut req = apply_kimi_coding_agent_headers(
        auth.apply(
            client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept-Encoding", "identity"),
        )
        .await?,
        &api_base,
        Some(&model),
    );

    if send_openrouter_headers {
        req = req
            .header("HTTP-Referer", "https://github.com/jcode")
            .header("X-Title", "jcode");
    }
    req = apply_opencode_session_header(req, &api_base, conversation_id);
    req = apply_grok_cli_turn_headers(req, &auth, &model, conversation_id);

    // Clone only headers and transport, before serializing the (possibly very
    // large) conversation. Taking this builder makes the correction single-use.
    let mut adjustment = can_adjust_limit.then(|| req.try_clone()).flatten();
    let response = loop {
        let send = jcode_provider_core::transport::send_with_initial_response_timeout(
            req.json(request),
            stream_idle_timeout,
        );
        // Auth above can persist rotated credentials. Cancel the network wait,
        // not the credential commit, if the request owner goes away.
        let Some(response) = while_consumer_open(&tx, send).await else {
            return Ok(());
        };
        let response = response.with_context(|| {
            let hint = if azure_responses {
                "Hint: check the Azure deployment and that the endpoint supports /openai/v1/responses."
            } else {
                local_endpoint_troubleshooting_hint(&api_base, &model)
            };
            format!(
                "Failed to send {request_kind} request\n  endpoint: {url}\n  model: {model}\n  auth: {}\n{hint}",
                auth.label()
            )
        })?;

        let connect_ms = connect_start.elapsed().as_millis();
        jcode_base::logging::info(&format!(
            "HTTP connection established in {}ms (status={})",
            connect_ms,
            response.status()
        ));

        if response.status().is_success() {
            break response;
        }
        let status = response.status();
        let same_endpoint = response.url().as_str() == url;
        // Some providers (e.g. Openference) send the requested delay only in
        // the JSON body (`retry_after_seconds`) with no `Retry-After` header,
        // so the header hint is preferred and the body is the fallback.
        let header_retry_after = jcode_provider_core::retry_after::retry_after(response.headers());
        let Some(body) = while_consumer_open(
            &tx,
            jcode_base::util::http_error_body(response, "HTTP error"),
        )
        .await
        else {
            return Ok(());
        };
        let retry_after = header_retry_after
            .or_else(|| jcode_provider_core::retry_after::retry_after_body(&body));
        if status == reqwest::StatusCode::PAYMENT_REQUIRED
            && same_endpoint
            && retry_after.is_none()
            && let Some(retry) = adjustment.take()
            && let Some(limit) = affordable_output_limit(&body)
            && jcode_provider_core::recovery::turn_stop(&body).is_none()
            && !tx.is_closed()
        {
            jcode_base::logging::info(&format!(
                "OpenRouter declined the default output limit, retrying once with max_tokens={limit}"
            ));
            request["max_tokens"] = Value::from(limit);
            req = retry;
            continue;
        }
        let hint = if azure_responses && !matches!(status.as_u16(), 401..=403 | 429 | 500..=599) {
            "Hint: check the Azure deployment and that the endpoint supports /openai/v1/responses."
        } else {
            response_hint(status.as_u16(), &body, &api_base, &model)
        };
        return Err(jcode_provider_core::retry_after::error_with_retry_after(
            format!(
                "{request_kind} request failed\n  endpoint: {}\n  model: {}\n  auth: {}\n  status: {}\n  response: {}\n{}",
                url,
                model,
                auth.label(),
                status,
                body,
                hint
            ),
            retry_after,
        ));
    };

    // Use the resolved auth for this exact POST. Looking up the profile or
    // environment again could report a later edit or a different session.
    if tx
        .send(Ok(StreamEvent::ServingRoute {
            model: request["model"].as_str().unwrap_or(&model).to_owned(),
            auth_method: access_method(&auth, &api_base),
        }))
        .await
        .is_err()
    {
        return Ok(());
    }
    let _ = tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::WaitingForResponse,
        }))
        .await;

    let mut stream: Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send>> = if azure_responses {
        Box::pin(jcode_provider_openai::stream::OpenAIResponsesStream::new(
            response.bytes_stream(),
        ))
    } else if responses_api {
        Box::pin(super::opencode_go_responses::ResponsesStream::new(
            response.bytes_stream(),
        ))
    } else {
        Box::pin(OpenRouterStream::new(
            response.bytes_stream(),
            model.clone(),
            provider_pin,
        ))
    };

    // Idle timeout between streamed chunks. Configurable so slow reasoning
    // models (e.g. DeepSeek) that think silently for minutes before emitting
    // tokens don't trip a premature timeout (issue #196). Resolved from
    // `[provider] stream_idle_timeout_secs` / `JCODE_STREAM_IDLE_TIMEOUT_SECS`,
    // defaulting to 180s. Shared with the native provider paths (issue #434).
    let idle_timeout_secs = stream_idle_timeout.as_secs();

    let mut saw_message_end = false;
    loop {
        let Some(next) = while_consumer_open(
            &tx,
            tokio::time::timeout(stream_idle_timeout, stream.next()),
        )
        .await
        else {
            return Ok(());
        };
        let event = match next {
            // An error event inside a 200 stream (a proxy relaying the
            // upstream's 503, or a provider's "deploying" notice) ends the
            // turn if forwarded. When it is transient, fail this attempt
            // instead so the retry loop resends it. Azure Responses errors are
            // classified by `azure_response_failure` below instead.
            Ok(Some(Ok(StreamEvent::Error {
                message,
                retry_after_secs,
            }))) if !azure_responses && is_retryable_error(&message.to_lowercase()) => {
                let wait = retry_after_secs
                    .map(std::time::Duration::from_secs)
                    .or_else(|| {
                        is_deploy_message(&message.to_lowercase()).then_some(deploy_retry_wait())
                    });
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "OpenAI-compatible stream error\n  endpoint: {}\n  model: {}\n  auth: {}\n  error: {}",
                        url,
                        model,
                        auth.label(),
                        message
                    ),
                    wait.map(jcode_provider_core::retry_after::RetryAfter::after),
                ));
            }
            Ok(Some(Ok(event))) => event,
            Ok(Some(Err(e))) => anyhow::bail!(
                "OpenAI-compatible stream error\n  endpoint: {}\n  model: {}\n  auth: {}\n  error: {:#}",
                url,
                model,
                auth.label(),
                e
            ),
            Ok(None) => break, // stream ended normally
            Err(_) => {
                jcode_base::logging::warn(&format!(
                    "OpenRouter SSE stream timed out (no data for {}s)",
                    idle_timeout_secs
                ));
                anyhow::bail!(
                    "OpenAI-compatible stream timeout\n  endpoint: {}\n  model: {}\n  auth: {}\n  timeout: no data received for {} seconds\n{}",
                    url,
                    model,
                    auth.label(),
                    idle_timeout_secs,
                    local_endpoint_troubleshooting_hint(&api_base, &model)
                );
            }
        };
        spend.observe(&event);
        if matches!(
            event,
            StreamEvent::MessageEnd { .. } | StreamEvent::Error { .. }
        ) && let Some(receipt) = spend.finish().await
            && tx.send(Ok(receipt)).await.is_err()
        {
            return Ok(());
        }
        if azure_responses {
            if let StreamEvent::Error {
                message,
                retry_after_secs,
            } = &event
            {
                return Err(azure_response_failure(message, *retry_after_secs));
            }
            if matches!(event, StreamEvent::MessageEnd { .. }) {
                saw_message_end = true;
            }
        }
        let failed = matches!(event, StreamEvent::Error { .. });
        if tx.send(Ok(event)).await.is_err() || failed {
            return Ok(());
        }
        if saw_message_end {
            break;
        }
    }

    if azure_responses && !saw_message_end {
        return Err(anyhow::Error::new(AzureResponseFailure {
            retryable: true,
            source: anyhow::anyhow!(
                "Azure OpenAI Responses stream ended before response.completed"
            ),
        }));
    }

    Ok(())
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
